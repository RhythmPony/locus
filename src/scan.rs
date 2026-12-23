// 扫描照片目录，并把同目录、同文件名的 RAW / 附属文件归为一组
use crate::args::Args;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

const RAW: [&str; 4] = ["dng", "nef", "cr2", "arw"]; // 受支持的 RAW
// 不受支持的 RAW：原位保留，只在报告中注明
const OTHER_RAW: [&str; 4] = ["cr3", "raf", "orf", "rw2"];
const SIDECARS: [&str; 3] = ["xmp", "aae", "mov"];

pub struct Group {
    pub main: PathBuf,
    pub companions: Vec<PathBuf>,
    pub left: Vec<PathBuf>, // 同名但原位保留的文件
}

#[derive(Default)]
pub struct Scan {
    pub groups: Vec<Group>,
    pub skipped: BTreeMap<String, usize>, // 扩展名 → 数量
    pub errors: Vec<String>,
}

fn extension(path: &Path) -> String {
    path.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

pub fn globs(patterns: &[String]) -> Result<GlobSet, String> {
    let mut set = GlobSetBuilder::new();
    for p in patterns {
        let p = p.replace('\\', "/");
        let glob = GlobBuilder::new(p.trim_end_matches('/')).case_insensitive(true).literal_separator(true).build();
        set.add(glob.map_err(|e| format!("-x 模式无效：{e}"))?);
    }
    set.build().map_err(|e| e.to_string())
}

/// excluded：需要自动排除的目录（输出目录、归档根目录）
pub fn scan(args: &Args, excluded: &[PathBuf]) -> Result<Scan, String> {
    let root = std::path::absolute(&args.input).map_err(|e| e.to_string())?;
    let patterns = globs(&args.excludes)?;
    let real_root = fs::canonicalize(&root).map_err(|e| e.to_string())?;
    // 等于或包含输入目录的不能排除，否则什么都扫不到
    let excluded: Vec<PathBuf> = excluded
        .iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .filter(|p| !real_root.starts_with(p))
        .collect();
    let mut result = Scan::default();
    let mut files = Vec::new();
    let walker = WalkDir::new(&root)
        .max_depth(if args.recursive { usize::MAX } else { 1 })
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let relative = e.path().strip_prefix(&root).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            if patterns.is_match(e.file_name()) || patterns.is_match(&relative) {
                return false;
            }
            !(e.file_type().is_dir() && !excluded.is_empty() && fs::canonicalize(e.path()).is_ok_and(|p| excluded.contains(&p)))
        });
    for entry in walker {
        match entry {
            Err(e) => result.errors.push(e.to_string()),
            Ok(e) if e.file_type().is_file() => files.push(e.into_path()),
            Ok(_) => {}
        }
    }
    group(files, &args.extensions, &mut result);
    Ok(result)
}

fn key(path: &Path) -> (PathBuf, String) {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    (path.parent().map(Path::to_path_buf).unwrap_or_default(), stem)
}

// 主文件优先级：JPEG > HEIC > 其他图片 > RAW；RAW 只在没有同名图片时作为主文件
fn rank(ext: &str) -> u8 {
    match ext {
        "jpg" | "jpeg" => 0,
        "heic" | "heif" => 1,
        e if RAW.contains(&e) => 3,
        _ => 2,
    }
}

fn group(files: Vec<PathBuf>, wanted: &[String], result: &mut Scan) {
    let is_wanted = |p: &Path| wanted.contains(&extension(p));
    let mut mains: Vec<PathBuf> = files.iter().filter(|p| is_wanted(p) && rank(&extension(p)) < 3).cloned().collect();
    mains.sort_by_key(|p| rank(&extension(p)));
    let mut owner: HashMap<(PathBuf, String), usize> = HashMap::new();
    for (i, p) in mains.iter().enumerate() {
        owner.entry(key(p)).or_insert(i);
    }
    // 没有同名图片的 RAW 单独成组
    for p in files.iter().filter(|p| is_wanted(p) && rank(&extension(p)) == 3) {
        owner.entry(key(p)).or_insert_with(|| {
            mains.push(p.clone());
            mains.len() - 1
        });
    }
    let mut groups: Vec<Group> = mains.into_iter().map(|main| Group { main, companions: Vec::new(), left: Vec::new() }).collect();
    for p in files {
        let ext = extension(&p);
        // RAW 须被 -e 选中才跟随；XMP、AAE、MOV 跟随受支持的主照片
        let companion = SIDECARS.contains(&ext.as_str()) || (RAW.contains(&ext.as_str()) && is_wanted(&p));
        let unsupported_raw = OTHER_RAW.contains(&ext.as_str()) || (RAW.contains(&ext.as_str()) && !is_wanted(&p));
        match owner.get(&key(&p)) {
            Some(&i) if groups[i].main == p => {}
            Some(&i) if companion => groups[i].companions.push(p),
            _ if is_wanted(&p) && rank(&ext) < 3 => {}
            found => {
                if let Some(&i) = found {
                    if unsupported_raw || ext == "mp4" {
                        groups[i].left.push(p.clone());
                    }
                }
                *result.skipped.entry(ext).or_default() += 1;
            }
        }
    }
    groups.sort_by(|a, b| a.main.cmp(&b.main));
    result.groups = groups;
}
