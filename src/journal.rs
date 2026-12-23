// 操作日志：每一步执行前先落盘，用于失败回滚、中断恢复和手动撤销
use crate::{
    archive::{hash, Item},
    args::Action,
    output,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Entry {
    Mkdir { path: PathBuf },
    Plan { from: PathBuf, to: PathBuf, hash: String, action: Action },
    Created { to: PathBuf },
    Done { to: PathBuf },
    RemoveSource { to: PathBuf },
    Layer(output::LayerChange),
    BackupDone,
    LayerDone { fingerprint: String },
    Commit,
    Undone,
}

pub struct Journal {
    file: File, // 运行期间持有独占锁
}

impl Journal {
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
        file.try_lock().map_err(|_| io::Error::other("日志正被另一个 locus 使用"))?;
        file.set_len(0)?;
        Ok(Self { file })
    }

    pub fn log(&mut self, entry: &Entry) -> io::Result<()> {
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.sync_data()
    }

    pub fn create_dirs(&mut self, dir: &Path) -> io::Result<()> {
        let mut missing: Vec<&Path> = dir.ancestors().take_while(|p| !p.as_os_str().is_empty() && !p.exists()).collect();
        missing.reverse();
        for path in missing {
            self.log(&Entry::Mkdir { path: path.into() })?;
            fs::create_dir(path)?;
        }
        Ok(())
    }

}

/// 执行一个归档项，可多线程调用（目录须事先建好）；任何错误都交给调用方回滚整批
pub fn execute(journal: &Mutex<Journal>, item: &Item, action: Action) -> io::Result<()> {
    let (from, to) = (&item.from, &item.to);
    let log = |e: &Entry| journal.lock().map_err(|_| io::Error::other("日志锁已损坏"))?.log(e);
    log(&Entry::Plan { from: from.clone(), to: to.clone(), hash: item.hash.clone(), action })?;
    // move 优先用硬链接（同一磁盘卷内瞬间完成，且不会覆盖），不支持时复制
    let linked = match action {
        Action::Copy => false,
        Action::Move => fs::hard_link(from, to).is_ok(),
        Action::Hardlink => {
            fs::hard_link(from, to)?;
            true
        }
    };
    if linked {
        log(&Entry::Created { to: to.clone() })?;
    } else {
        copy_new(from, to, || log(&Entry::Created { to: to.clone() }))?;
    }
    if hash(to)? != item.hash {
        return Err(io::Error::other("校验失败：归档文件内容与源文件不一致"));
    }
    log(&Entry::Done { to: to.clone() })?;
    if action == Action::Move {
        log(&Entry::RemoveSource { to: to.clone() })?;
        fs::remove_file(from)?;
    }
    Ok(())
}

// 只创建新文件，从不覆盖
fn copy_new(from: &Path, to: &Path, mut created: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut input = File::open(from)?;
    let mut out = OpenOptions::new().write(true).create_new(true).open(to)?;
    created()?;
    io::copy(&mut input, &mut out)?;
    if let Ok(time) = input.metadata()?.modified() {
        out.set_modified(time)?;
    }
    out.sync_all()
}

fn read(path: &Path) -> io::Result<Vec<Entry>> {
    let mut text = String::new();
    File::open(path)?.read_to_string(&mut text)?;
    // 断电时最后一行可能不完整，忽略
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

fn finished(entries: &[Entry]) -> bool {
    matches!(entries.last(), Some(Entry::Commit | Entry::Undone))
}

/// 撤销日志记录的全部改动；返回未能撤销的项目说明
pub fn revert(path: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let entries = read(path)?;
    if entries.is_empty() {
        return Err("日志为空或格式无法识别".into());
    }
    if matches!(entries.last(), Some(Entry::Undone)) {
        return Ok(vec![]);
    }
    let committed = finished(&entries);
    let paths = |f: fn(&Entry) -> Option<&PathBuf>| entries.iter().filter_map(f).collect::<HashSet<_>>();
    let created = paths(|e| if let Entry::Created { to } = e { Some(to) } else { None });
    let done = paths(|e| if let Entry::Done { to } = e { Some(to) } else { None });
    let removed = paths(|e| if let Entry::RemoveSource { to } = e { Some(to) } else { None });
    let backup_done = entries.iter().any(|e| matches!(e, Entry::BackupDone));
    let fingerprint = entries.iter().find_map(|e| if let Entry::LayerDone { fingerprint } = e { Some(fingerprint.as_str()) } else { None });

    let mut problems = Vec::new();
    for entry in entries.iter().rev() {
        let result: Result<(), Box<dyn std::error::Error>> = (|| {
            match entry {
                Entry::Layer(change) if committed && superseded(path, change) => {
                    eprintln!("提示：图层 {} 已被后来的运行覆盖，保留不动", change.name);
                }
                Entry::Layer(change) if committed => change.undo(fingerprint)?,
                Entry::Layer(change) => change.rollback(backup_done)?,
                Entry::Plan { from, to, hash: expected, .. } => {
                    if !to.exists() {
                        if removed.contains(to) && !from.exists() {
                            return Err(format!("{} 已不存在，无法还原到 {}", to.display(), from.display()).into());
                        }
                        return Ok(());
                    }
                    let same = hash(to)? == *expected;
                    // 没有记录到“已创建”的文件，只有内容一致时才认定是本次产生的
                    if !created.contains(to) && !same {
                        return Ok(());
                    }
                    // 已完成但之后被修改过：保留
                    if done.contains(to) && !same {
                        return Err(format!("{} 已被修改，保留不动", to.display()).into());
                    }
                    if removed.contains(to) && !from.exists() {
                        if let Some(dir) = from.parent() {
                            fs::create_dir_all(dir)?;
                        }
                        if fs::hard_link(to, from).is_err() {
                            copy_new(to, from, || Ok(()))?;
                        }
                    }
                    // 源文件内容确认无误后才删除归档文件，避免丢掉唯一副本
                    if from.is_file() && hash(from)? == *expected {
                        fs::remove_file(to)?;
                    } else {
                        return Err(format!("{} 缺失或内容已变化，保留 {}", from.display(), to.display()).into());
                    }
                }
                Entry::Mkdir { path } => {
                    let _ = fs::remove_dir(path); // 非空目录保留
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = result {
            problems.push(e.to_string());
        }
    }
    if problems.is_empty() {
        let mut file = OpenOptions::new().append(true).open(path)?;
        writeln!(file, "\n{}", serde_json::to_string(&Entry::Undone)?)?;
    }
    Ok(problems)
}

// 同一目录中是否有更晚的、未撤销的运行写过同一个图层
fn superseded(current: &Path, change: &output::LayerChange) -> bool {
    let Some(dir) = current.parent().map(|d| if d.as_os_str().is_empty() { Path::new(".") } else { d }) else { return false };
    let Ok(files) = fs::read_dir(dir) else { return false };
    files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).any(|p| {
        read(&p).is_ok_and(|entries| {
            matches!(entries.last(), Some(Entry::Commit))
                && entries.iter().any(|e| {
                    matches!(e, Entry::Layer(other) if other.time > change.time && other.dir == change.dir && other.name == change.name)
                })
        })
    })
}

/// 目录中未完成（上次中断）且没有被其他进程占用的日志
pub fn pending(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_journal.jsonl")))
        .filter(|p| File::open(p).is_ok_and(|f| f.try_lock_shared().is_ok()))
        .filter(|p| read(p).is_ok_and(|e| !e.is_empty() && !finished(&e)))
        .collect()
}
