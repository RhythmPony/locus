// 归档计划：先算出每个文件的目标路径（不改动任何文件），执行与预览共用
use std::{
    collections::HashMap,
    fs::File,
    io,
    path::{Path, PathBuf},
};

pub fn hash(path: &Path) -> io::Result<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(File::open(path)?)?;
    Ok(hasher.finalize().to_hex().to_string())
}

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    New,
    Duplicate,
}

pub struct Item {
    pub from: PathBuf,
    pub to: PathBuf,
    pub hash: String,
    pub state: State,
}

/// 记录本批次中已计划占用的目标，Windows 文件名不区分大小写
#[derive(Default)]
pub struct Planner {
    taken: HashMap<String, String>,
}

fn key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) { s.to_lowercase().replace('\\', "/") } else { s.into_owned() }
}

impl Planner {
    fn state(&self, to: &Path, hash_from: &str) -> io::Result<Option<State>> {
        if let Some(existing) = self.taken.get(&key(to)) {
            return Ok((existing == hash_from).then_some(State::Duplicate));
        }
        match to.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Some(State::New)),
            Err(e) => Err(e),
            Ok(m) => Ok((m.is_file() && hash(to)? == hash_from).then_some(State::Duplicate)),
        }
    }

    /// 同组文件使用相同的序号，保证配对关系不被打乱
    pub fn plan(&mut self, sources: &[&Path], dest: &Path) -> io::Result<Vec<Item>> {
        let hashes = sources.iter().map(|p| hash(p)).collect::<io::Result<Vec<_>>>()?;
        let stem = dest.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        'next: for n in 0..10000 {
            let main = if n == 0 { dest.to_path_buf() } else { dest.with_file_name(format!("{stem}_{n}{ext}")) };
            let mut items = Vec::new();
            for (i, (from, h)) in sources.iter().zip(&hashes).enumerate() {
                let to = if i == 0 { main.clone() } else { main.with_extension(from.extension().unwrap_or_default()) };
                let Some(state) = self.state(&to, h)? else { continue 'next };
                items.push(Item { from: from.to_path_buf(), to, hash: h.clone(), state });
            }
            for item in &items {
                self.taken.insert(key(&item.to), item.hash.clone());
            }
            return Ok(items);
        }
        Err(io::Error::other("重名文件过多"))
    }
}
