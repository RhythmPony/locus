// 交互模式的“当前参数”与输入行解析
use crate::{args, scan, template::Template};
use std::collections::BTreeMap;

const UNSET: &str = "未设置";

// (参数, 名称, 默认值说明)；默认值为 None 表示必需
const PARAMS: [(&str, &str, Option<&str>); 11] = [
    ("-i", "照片文件夹", None),
    ("-d", "输出目录", None),
    ("-n", "图层名称", None),
    ("-m", "归档模板", Some(UNSET)),
    ("-a", "归档动作", Some("copy")),
    ("-r", "递归子文件夹", Some("y")),
    ("-cs", "输出坐标系", Some("WGS84")),
    ("-e", "扩展名", Some("全部支持的格式")),
    ("-x", "排除项", Some(UNSET)),
    ("-o", "覆盖同名图层", Some("n")),
    ("-j", "线程数", Some("CPU 核数")),
];

// 三列：参数（* 为必需）、名称、当前值
// 名称全是中文，每个字占 2 列：按显示宽度补空格，第三列才能上下对齐
fn row(key: &str, required: bool, label: &str, value: &str) -> String {
    let key = format!("{key}{}", if required { "*" } else { "" });
    let pad = " ".repeat(14usize.saturating_sub(label.chars().count() * 2));
    format!("  {key:<11}{label}{pad}{value}\n")
}

#[derive(Default, Clone)]
pub struct Settings {
    values: BTreeMap<&'static str, String>,
    excludes: Vec<String>, // -x 逐次追加
    dry_run: bool,
}

impl Settings {
    /// 整行一起生效：任何一项有错，当前参数都保持不变
    pub fn apply(&mut self, tokens: &[String]) -> Result<(), String> {
        let mut next = self.clone();
        let mut it = tokens.iter();
        while let Some(token) = it.next() {
            if token == "--dry-run" {
                next.dry_run = !next.dry_run;
                continue;
            }
            let (key, ..) = PARAMS.iter().find(|p| p.0 == token).ok_or_else(|| format!("未知参数：{token}"))?;
            let value = it.next().ok_or_else(|| format!("参数 {key} 缺少取值"))?;
            if *key == "-x" {
                if value.is_empty() {
                    next.excludes.clear();
                } else {
                    check(key, value)?;
                    next.excludes.push(value.clone());
                }
            } else if value.is_empty() {
                next.values.remove(key); // "" 恢复默认
            } else {
                check(key, value)?;
                next.values.insert(key, value.clone());
            }
        }
        *self = next;
        Ok(())
    }

    pub fn tokens(&self) -> Vec<String> {
        let mut t: Vec<String> = self.values.iter().flat_map(|(k, v)| [k.to_string(), v.clone()]).collect();
        t.extend(self.excludes.iter().flat_map(|x| ["-x".to_string(), x.clone()]));
        if self.dry_run {
            t.push("--dry-run".into());
        }
        t
    }

    /// 当前参数一览：按固定顺序列出，已输入和默认值直接显示，没有值的显示“未设置”
    pub fn describe(&self) -> String {
        let mut s = String::new();
        for (key, label, default) in PARAMS {
            let set = if key == "-x" {
                (!self.excludes.is_empty()).then(|| self.excludes.join("  "))
            } else {
                self.values.get(key).cloned()
            };
            let value = set.unwrap_or_else(|| default.unwrap_or(UNSET).into());
            // 默认值为 None 表示必需；可选参数没有默认值时记为 UNSET
            s += &row(key, default.is_none(), label, &value);
        }
        s += &row("--dry-run", false, "仅预览", if self.dry_run { "开" } else { "关" });
        s
    }

    pub fn missing_required(&self) -> Vec<&'static str> {
        PARAMS.iter().filter(|p| p.2.is_none() && !self.values.contains_key(p.0)).map(|p| p.0).collect()
    }
}

// 输入时立即校验单个取值
fn check(key: &str, value: &str) -> Result<(), String> {
    match key {
        "-m" => Template::parse(value).map(drop),
        "-x" => scan::globs(&[value.to_string()]).map(drop),
        "-i" if !std::path::Path::new(value).is_dir() => Err(format!("-i 不是文件夹：{value}")),
        "-i" | "-d" => Ok(()),
        _ => {
            // 借用命令行解析器，必需参数用占位值
            let mut t: Vec<String> = ["-i", ".", "-d", "."].map(String::from).to_vec();
            if key != "-n" {
                t.extend(["-n", "x"].map(String::from));
            }
            if key == "-a" {
                t.extend(["-m", "./"].map(String::from));
            }
            t.extend([key.to_string(), value.to_string()]);
            args::parse(&t).map(drop)
        }
    }
}

/// 按空白拆分；双引号内可含空格，连写两个双引号表示字面双引号；反斜杠不转义
pub fn split_line(line: &str) -> Result<Vec<String>, String> {
    let (mut tokens, mut current, mut has_token, mut quoted) = (Vec::new(), String::new(), false, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                current.push('"');
                chars.next();
            }
            '"' => {
                quoted = !quoted;
                has_token = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if quoted {
        return Err("双引号没有成对出现".into());
    }
    if has_token {
        tokens.push(current);
    }
    Ok(tokens)
}
