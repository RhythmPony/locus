// 主流程：扫描 → 读取 EXIF → 归档 → 写图层 → 报告
use crate::{
    archive::{self, Item, Planner, State},
    args::{Action, Args},
    journal::{self, Entry, Journal},
    meta::{self, Meta},
    output, scan,
    template::Template,
};
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, HashMap},
    error::Error,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

pub static INTERRUPTED: AtomicBool = AtomicBool::new(false);
pub static RUNNING: AtomicBool = AtomicBool::new(false);

fn check_interrupt() -> Result<(), Box<dyn Error>> {
    if INTERRUPTED.load(Ordering::SeqCst) {
        return Err("已被 Ctrl+C 中断".into());
    }
    Ok(())
}

pub struct Record {
    pub source: PathBuf,
    pub source_text: String,
    pub new_text: Option<String>,
    pub file_name: Option<String>,
    pub taken_text: Option<String>,
    pub meta: Meta,
    hash: String,
    companions: Vec<PathBuf>,
    left: Vec<PathBuf>,
    items: Vec<Item>,
    errors: Vec<String>,
}

fn extract(group: scan::Group, need_hash: bool) -> Record {
    let source = group.main;
    let mut errors = Vec::new();
    let meta = meta::read(&source).unwrap_or_else(|e| {
        errors.push(e);
        Meta::default()
    });
    let hash = if need_hash {
        archive::hash(&source).unwrap_or_default()
    } else {
        String::new()
    };
    Record {
        source_text: source.to_string_lossy().into_owned(),
        file_name: source.file_name().map(|n| n.to_string_lossy().into_owned()),
        taken_text: meta.taken.map(|t| {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                t[0], t[1], t[2], t[3], t[4], t[5]
            )
        }),
        source,
        new_text: None,
        meta,
        hash,
        companions: group.companions,
        left: group.left,
        items: Vec::new(),
        errors,
    }
}

/// 批次内去重的结果
struct Deduped {
    unique: Vec<Record>,
    duplicates: Vec<(Record, usize)>, // 重复记录，及其对应保留项在 unique 中的下标
    hashes: HashMap<PathBuf, String>, // 已算过的哈希，归档时复用
}

/// 批次内内容相同的照片只保留一份（优先附属文件多的，其次路径靠前的）
fn dedup(records: Vec<Record>) -> Deduped {
    // 大小不同的文件内容一定不同，只对大小相同的算哈希
    let sizes: Vec<Option<u64>> = records
        .iter()
        .map(|r| fs::metadata(&r.source).ok().map(|m| m.len()))
        .collect();
    let mut by_size: BTreeMap<u64, usize> = BTreeMap::new();
    sizes
        .iter()
        .flatten()
        .for_each(|s| *by_size.entry(*s).or_default() += 1);
    let hashes: Vec<Option<String>> = records
        .par_iter()
        .zip(&sizes)
        .map(|(r, size)| {
            size.filter(|s| by_size[s] > 1)
                .and_then(|_| archive::hash(&r.source).ok())
        })
        .collect();

    let mut order: Vec<usize> = (0..records.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(records[i].companions.len()), i));
    let mut keeper: HashMap<&str, usize> = HashMap::new();
    let mut same_as = vec![None; records.len()];
    for i in order {
        if let Some(h) = &hashes[i] {
            let first = *keeper.entry(h).or_insert(i);
            if first != i {
                same_as[i] = Some(first);
            }
        }
    }

    let cache = records
        .iter()
        .zip(&hashes)
        .filter_map(|(r, h)| Some((r.source.clone(), h.clone()?)))
        .collect();
    let mut new_index = vec![0; records.len()];
    for (n, i) in (0..records.len())
        .filter(|&i| same_as[i].is_none())
        .enumerate()
    {
        new_index[i] = n;
    }
    let (mut unique, mut duplicates) = (Vec::new(), Vec::new());
    for (i, r) in records.into_iter().enumerate() {
        match same_as[i] {
            None => unique.push(r),
            Some(k) => duplicates.push((r, new_index[k])),
        }
    }
    Deduped {
        unique,
        duplicates,
        hashes: cache,
    }
}

/// 计算全部目标路径，不改动任何文件。哈希多线程计算，序号按顺序分配
fn plan(
    records: &mut [Record],
    template: &Template,
    cache: HashMap<PathBuf, String>,
) -> Result<(), String> {
    let mut planner = Planner::with_cache(cache);
    planner.prefetch(
        records
            .iter()
            .flat_map(|r| std::iter::once(&r.source).chain(&r.companions))
            .map(PathBuf::as_path)
            .collect(),
    );
    let mut dests = Vec::with_capacity(records.len());
    for r in records.iter() {
        if template.uses("HASH") && r.hash.is_empty() {
            return Err(format!("无法读取：{}", r.source_text));
        }
        dests.push(
            std::path::absolute(template.render(&r.source, &r.meta, &r.hash))
                .map_err(|e| e.to_string())?,
        );
    }
    planner.prefetch(
        dests
            .iter()
            .filter(|d| d.is_file())
            .map(PathBuf::as_path)
            .collect(),
    );
    for (r, dest) in records.iter_mut().zip(dests) {
        check_interrupt().map_err(|e| e.to_string())?;
        let sources: Vec<&Path> = std::iter::once(&r.source)
            .chain(&r.companions)
            .map(PathBuf::as_path)
            .collect();
        r.items = planner
            .plan(&sources, &dest)
            .map_err(|e| format!("归档 {} 失败：{e}", r.source_text))?;
        r.new_text = r.items.first().map(|i| i.to.to_string_lossy().into_owned());
    }
    Ok(())
}

fn describe(item: &Item, action: Action) -> &'static str {
    match (item.state, action) {
        (State::Duplicate, Action::Move) => "duplicate (source kept)",
        (State::Duplicate, _) => "duplicate",
        (State::New, Action::Copy) => "copy",
        (State::New, Action::Move) => "move",
        (State::New, Action::Hardlink) => "hardlink",
    }
}

fn csv_line(fields: &[&str]) -> String {
    let quoted: Vec<String> = fields
        .iter()
        .map(|f| format!("\"{}\"", f.replace('"', "\"\"")))
        .collect();
    quoted.join(",") + "\r\n"
}

/// 报告、日志、计划文件所在目录；GDB 输出时为 .gdb 的上一级
fn report_dir(output: &Path) -> PathBuf {
    if output::is_gdb(output) {
        output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf()
    } else {
        output.to_path_buf()
    }
}

/// 时间戳；同一秒内重复运行时追加序号
fn unique_stamp(dirs: &[&Path], name: &str) -> String {
    let now = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    let used = |stamp: &str| {
        ["report.csv", "journal.jsonl", "plan.csv"]
            .iter()
            .any(|kind| {
                dirs.iter()
                    .any(|d| d.join(format!("{name}_{stamp}_{kind}")).exists())
            })
    };
    let mut stamp = now.clone();
    let mut n = 1;
    while used(&stamp) {
        stamp = format!("{now}_{n}");
        n += 1;
    }
    stamp
}

/// 每个归档文件一行；duplicates 是批次内去重掉的照片
fn write_report(
    path: &Path,
    records: &[Record],
    duplicates: &[(Record, usize)],
    scan_notes: &[(&str, String)],
    action: Option<Action>,
    result: &str,
) -> std::io::Result<()> {
    let mut csv = String::from("\u{feff}")
        + &csv_line(&[
            "SRC_PATH", "NEW_PATH", "GEO", "ARCHIVE", "RESULT", "MESSAGE",
        ]);
    let geo = |r: &Record| {
        if r.meta.position.is_some() {
            "yes"
        } else {
            "no"
        }
    };
    let message = |r: &Record| {
        let left = r
            .left
            .iter()
            .map(|p| format!("同名文件原位保留：{}", p.display()));
        r.errors
            .iter()
            .cloned()
            .chain(r.meta.warning.clone())
            .chain(left)
            .collect::<Vec<_>>()
            .join("；")
    };
    for r in records {
        if r.items.is_empty() {
            csv += &csv_line(&[&r.source_text, "", geo(r), "", result, &message(r)]);
        }
        for i in &r.items {
            let how = action.map_or("", |a| describe(i, a));
            csv += &csv_line(&[
                &i.from.to_string_lossy(),
                &i.to.to_string_lossy(),
                geo(r),
                how,
                result,
                &message(r),
            ]);
        }
    }
    for (r, keep) in duplicates {
        let kept = &records[*keep];
        let mut note = format!("与 {} 内容相同，未归档、未生成点", kept.source_text);
        if !message(r).is_empty() {
            note = note + "；" + &message(r);
        }
        csv += &csv_line(&[
            &r.source_text,
            kept.new_text.as_deref().unwrap_or(""),
            geo(r),
            "duplicate",
            result,
            &note,
        ]);
    }
    for (status, message) in scan_notes {
        csv += &csv_line(&["", "", "", status, result, message]);
    }
    fs::write(path, csv)
}

/// 返回是否有单个文件出错
pub fn run(args: Args) -> Result<bool, Box<dyn Error>> {
    // 在改动任何文件之前检查完所有参数
    let template = args.template.as_deref().map(Template::parse).transpose()?;
    output::configure_proj()?;
    let target = output::spatial_ref(&args.crs)?;
    let out = std::path::absolute(&args.output)?;

    // 先处理上次中断遗留的操作
    let base = report_dir(&out);
    for journal in journal::pending(&base) {
        if args.dry_run {
            eprintln!(
                "警告：存在未完成的运行，实际执行时会先回滚：{}",
                journal.display()
            );
            continue;
        }
        eprintln!("发现上次未完成的运行，正在回滚：{}", journal.display());
        let problems = journal::revert(&journal)?;
        if !problems.is_empty() {
            return Err(format!("回滚未完成，请处理后重试：{}", problems.join("；")).into());
        }
    }

    let name = output::resolve_name(&out, &args.name, args.overwrite)?;

    let mut excluded = vec![out.clone()];
    if let Some(t) = &template {
        let root = t.root();
        let (r, i) = (
            std::path::absolute(&root)?,
            std::path::absolute(&args.input)?,
        );
        if i.starts_with(&r) {
            eprintln!("警告：归档根目录包含输入目录，再次运行时可能扫描到已归档的照片");
        }
        excluded.push(root);
    }
    let scan = scan::scan(&args, &excluded)?;
    println!("找到 {} 张照片", scan.groups.len());
    let groups = scan.groups;

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(args.jobs)
        .build()?;
    let need_hash = template.as_ref().is_some_and(|t| t.uses("HASH"));
    let extracted: Vec<Record> = pool.install(|| {
        groups
            .into_par_iter()
            .map(|g| extract(g, need_hash))
            .collect()
    });
    let Deduped {
        unique: mut records,
        duplicates,
        hashes,
    } = pool.install(|| dedup(extracted));

    let mut notes: Vec<(&str, String)> = scan
        .skipped
        .iter()
        .map(|(e, n)| ("skipped", format!("跳过扩展名 [{e}] 的文件 {n} 个")))
        .collect();
    notes.extend(scan.errors.iter().map(|e| ("error", e.clone())));

    let action = template.as_ref().map(|_| args.action);
    if let Some(t) = &template {
        pool.install(|| plan(&mut records, t, hashes))?;
    }
    let geo = records.iter().filter(|r| r.meta.position.is_some()).count();
    let count = |state| {
        records
            .iter()
            .flat_map(|r| &r.items)
            .filter(|i| i.state == state)
            .count()
    };
    println!("有坐标 {geo}，无坐标 {}", records.len() - geo);
    if !duplicates.is_empty() {
        println!("内容重复 {} 张，只处理一份", duplicates.len());
    }
    if let Some(a) = action {
        println!(
            "归档动作 {a:?}：处理 {} 个文件，重复跳过 {}",
            count(State::New),
            count(State::Duplicate)
        );
    }
    if !scan.skipped.is_empty() {
        let list: Vec<String> = scan
            .skipped
            .iter()
            .map(|(e, n)| format!("{}×{n}", if e.is_empty() { "无扩展名" } else { e }))
            .collect();
        println!("已跳过不处理的文件：{}", list.join("，"));
    }
    if args.dry_run {
        let stamp = unique_stamp(&[Path::new("."), &base], &name);
        let file = PathBuf::from(format!("{name}_{stamp}_plan.csv"));
        write_report(&file, &records, &duplicates, &notes, action, "dry-run")?;
        println!("预览完成，计划文件：{}", file.display());
        return Ok(false);
    }

    fs::create_dir_all(&base)?;
    let stamp = unique_stamp(&[&base], &name);
    let report = base.join(format!("{name}_{stamp}_report.csv"));
    let journal_file = base.join(format!("{name}_{stamp}_journal.jsonl"));
    let journal = Mutex::new(Journal::create(&journal_file)?);
    let log = |e: &Entry| -> Result<(), Box<dyn Error>> {
        Ok(journal.lock().map_err(|_| "日志锁已损坏")?.log(e)?)
    };

    // 归档和写图层作为一个整体，任一步失败都回滚
    let applied = (|| -> Result<(Option<output::LayerChange>, usize), Box<dyn Error>> {
        let items: Vec<&Item> = records
            .iter()
            .flat_map(|r| &r.items)
            .filter(|i| i.state == State::New)
            .collect();
        // 目录先按顺序建好，文件再多线程归档
        for item in &items {
            check_interrupt()?;
            let dir = item.to.parent().unwrap_or(Path::new("."));
            journal
                .lock()
                .map_err(|_| "日志锁已损坏")?
                .create_dirs(dir)?;
        }
        let failed = AtomicBool::new(false);
        let errors: Vec<String> = pool.install(|| {
            items
                .par_iter()
                .filter_map(|item| {
                    if failed.load(Ordering::SeqCst) || INTERRUPTED.load(Ordering::SeqCst) {
                        return None;
                    }
                    let error = journal::execute(&journal, item, args.action).err()?;
                    failed.store(true, Ordering::SeqCst);
                    Some(format!("归档 {} 失败：{error}", item.from.display()))
                })
                .collect()
        });
        if let Some(e) = errors.into_iter().next() {
            return Err(e.into());
        }
        check_interrupt()?;
        let points: Vec<&Record> = records
            .iter()
            .filter(|r| r.meta.position.is_some())
            .collect();
        if points.is_empty() {
            return Ok((None, 0));
        }
        let change = output::LayerChange::inspect(&out, &name)?;
        log(&Entry::Layer(change.clone()))?;
        change.backup()?;
        log(&Entry::BackupDone)?;
        let split = output::write(&out, &name, &points, &target, check_interrupt)?;
        log(&Entry::LayerDone {
            fingerprint: output::fingerprint(&out, &name)?,
        })?;
        Ok((Some(change), split))
    })();
    let applied = applied.and_then(|v| {
        log(&Entry::Commit)?;
        Ok(v)
    });
    drop(journal);

    let (change, split) = match applied {
        Ok(v) => v,
        Err(e) => {
            eprintln!("执行失败，正在回滚：{e}");
            let problems = journal::revert(&journal_file)?;
            let status = if problems.is_empty() {
                "rolled-back"
            } else {
                "rollback-incomplete"
            };
            write_report(&report, &records, &duplicates, &notes, action, status)?;
            if !problems.is_empty() {
                return Err(format!(
                    "回滚未完成：{}。处理后运行 --undo {}",
                    problems.join("；"),
                    journal_file.display()
                )
                .into());
            }
            return Err(format!("已回滚本次全部改动。原因：{e}").into());
        }
    };
    if let Some(c) = &change {
        c.discard_backup();
    }
    write_report(&report, &records, &duplicates, &notes, action, "ok")?;

    let failed = records.iter().filter(|r| !r.errors.is_empty()).count() + scan.errors.len();
    println!(
        "出错 {failed}\n报告：{}\n撤销：locus --undo \"{}\"",
        report.display(),
        journal_file.display()
    );
    if split > 0 {
        eprintln!("警告：{split} 条记录的路径超过 254 字节，已续写到 SRC_PATH2/NEW_PATH2 等字段");
    }
    match change {
        Some(_) => println!("图层：{}（{name}）", out.display()),
        None => println!("没有带坐标的照片，未生成图层"),
    }
    Ok(failed > 0)
}

pub fn undo(path: &str) -> Result<bool, Box<dyn Error>> {
    output::configure_proj()?;
    let path = Path::new(path);
    // 正在运行中的日志不能撤销
    fs::File::open(path)?
        .try_lock_shared()
        .map_err(|_| "该日志正被另一个 locus 使用")?;
    let problems = journal::revert(path)?;
    for p in &problems {
        eprintln!("未撤销：{p}");
    }
    if problems.is_empty() {
        println!("已撤销");
    }
    Ok(!problems.is_empty())
}
