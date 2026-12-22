// 命令行参数解析
use std::path::PathBuf;

pub const EXTENSIONS: [&str; 12] = ["jpg", "jpeg", "tif", "tiff", "heic", "heif", "png", "webp", "dng", "nef", "cr2", "arw"];

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Action {
    Copy,
    Move,
    Hardlink,
}

pub struct Args {
    pub action: Action,
    pub dry_run: bool,
    pub input: PathBuf,
    pub output: PathBuf,
    pub name: String,
    pub template: Option<String>,
    pub recursive: bool,
    pub crs: String,
    pub extensions: Vec<String>,
    pub excludes: Vec<String>,
    pub overwrite: bool,
    pub jobs: usize, // 0 = 自动
}

fn yes_no(key: &str, v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "y" => Ok(true),
        "n" => Ok(false),
        _ => Err(format!("{key} 只接受 y 或 n，收到：{v}")),
    }
}

pub fn parse(tokens: &[String]) -> Result<Args, String> {
    let (mut input, mut output, mut name, mut template) = (None, None, None, None);
    let mut action = None;
    let mut a = Args {
        action: Action::Copy,
        dry_run: false,
        input: PathBuf::new(),
        output: PathBuf::new(),
        name: String::new(),
        template: None,
        recursive: true,
        crs: "EPSG:4326".into(),
        extensions: EXTENSIONS.map(String::from).to_vec(),
        excludes: Vec::new(),
        overwrite: false,
        jobs: 0,
    };
    let mut it = tokens.iter();
    while let Some(key) = it.next() {
        if key == "--dry-run" {
            a.dry_run = true;
            continue;
        }
        let v = it.next().ok_or_else(|| format!("参数 {key} 缺少取值"))?;
        match key.as_str() {
            "-i" => input = Some(PathBuf::from(v)),
            "-d" => output = Some(PathBuf::from(v)),
            "-n" => name = Some(v.clone()),
            "-m" => template = Some(v.clone()).filter(|s| !s.is_empty()),
            "-a" => {
                action = Some(match v.to_ascii_lowercase().as_str() {
                    "copy" => Action::Copy,
                    "move" => Action::Move,
                    "hardlink" => Action::Hardlink,
                    _ => return Err(format!("-a 只接受 copy、move、hardlink，收到：{v}")),
                })
            }
            "-r" => a.recursive = yes_no(key, v)?,
            "-o" => a.overwrite = yes_no(key, v)?,
            "-cs" => a.crs = v.clone(),
            "-x" if v.is_empty() => a.excludes.clear(), // -x "" 清空
            "-x" => a.excludes.push(v.clone()),
            "-e" => {
                // 逗号或空格分隔都接受；PowerShell 中请写成 "jpg,heic"（加引号）
                a.extensions = v
                    .split([',', ' '])
                    .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                if let Some(bad) = a.extensions.iter().find(|e| !EXTENSIONS.contains(&e.as_str())) {
                    return Err(format!("不支持的扩展名：{bad}"));
                }
            }
            "-j" => a.jobs = v.parse().ok().filter(|n| *n > 0).ok_or("-j 必须是正整数")?,
            _ => return Err(format!("未知参数：{key}")),
        }
    }
    a.input = input.ok_or("缺少 -i")?;
    a.output = output.ok_or("缺少 -d")?;
    a.name = name.ok_or("缺少 -n")?;
    a.template = template;
    if action.is_some() && a.template.is_none() {
        return Err("-a 须与 -m 一起使用".into());
    }
    a.action = action.unwrap_or(Action::Copy);
    if a.name.trim().is_empty() || a.name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '.']) {
        return Err("-n 图层名不能为空，不能包含 \\ / : * ? \" < > | .".into());
    }
    if !a.input.is_dir() {
        return Err(format!("-i 不是文件夹：{}", a.input.display()));
    }
    Ok(a)
}
