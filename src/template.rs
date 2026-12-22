// 归档路径模板，例如 ./DIR/[YEAR]_[MONTH]/[BASENAME]_[HASH].[EXT]
use crate::meta::Meta;
use std::path::{Path, PathBuf};

const VARS: [&str; 13] = [
    "YEAR", "MONTH", "DAY", "DATE", "HOUR", "MAKE", "MODEL", "LENS", "GEO", "PARENT", "BASENAME", "HASH", "EXT",
];

enum Piece {
    Text(String),
    Var(&'static str),
}

pub struct Template {
    pieces: Vec<Piece>,
    directory_only: bool,
    append_ext: bool, // 最后一段是基础名，需要补原扩展名
}

impl Template {
    pub fn parse(s: &str) -> Result<Self, String> {
        let mut pieces = Vec::new();
        let mut text = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '[' | ']' if chars.peek() == Some(&c) => {
                    chars.next();
                    text.push(c);
                }
                '[' => {
                    let mut name = String::new();
                    loop {
                        match chars.next() {
                            Some(']') => break,
                            Some(c) => name.push(c),
                            None => return Err("模板中的 [ 没有闭合".into()),
                        }
                    }
                    let var = VARS
                        .into_iter()
                        .find(|v| v.eq_ignore_ascii_case(&name))
                        .ok_or_else(|| format!("未知模板变量：[{name}]"))?;
                    if !text.is_empty() {
                        pieces.push(Piece::Text(std::mem::take(&mut text)));
                    }
                    pieces.push(Piece::Var(var));
                }
                ']' => return Err("模板中有多余的 ]，字面量请写 ]]".into()),
                _ => text.push(c),
            }
        }
        let directory_only = text.ends_with(['/', '\\']);
        if !text.is_empty() {
            pieces.push(Piece::Text(text));
        }
        let ends_with_ext = matches!(pieces.as_slice(), [.., Piece::Text(t), Piece::Var("EXT")] if t.ends_with('.'));
        if pieces.is_empty() {
            return Err("-m 模板不能为空".into());
        }
        let append_ext = !directory_only && !ends_with_ext;
        Ok(Self { pieces, directory_only, append_ext })
    }

    pub fn uses(&self, var: &str) -> bool {
        self.pieces.iter().any(|p| matches!(p, Piece::Var(v) if *v == var))
    }

    /// 第一个变量之前的固定目录
    pub fn root(&self) -> PathBuf {
        let prefix = match self.pieces.first() {
            Some(Piece::Text(t)) => t.as_str(),
            _ => "",
        };
        match prefix.rfind(['/', '\\']) {
            Some(i) => PathBuf::from(&prefix[..=i]),
            None => PathBuf::from("."),
        }
    }

    pub fn render(&self, src: &Path, meta: &Meta, hash: &str) -> PathBuf {
        let os = |v: Option<&std::ffi::OsStr>| v.map(|s| s.to_string_lossy().into_owned());
        let mut out = String::new();
        for piece in &self.pieces {
            let var = match piece {
                Piece::Text(t) => {
                    out.push_str(t);
                    continue;
                }
                Piece::Var(v) => *v,
            };
            let time = |f: fn([u32; 6]) -> String| meta.taken.map(f);
            let value = match var {
                "YEAR" => time(|t| format!("{:04}", t[0])),
                "MONTH" => time(|t| format!("{:02}", t[1])),
                "DAY" => time(|t| format!("{:02}", t[2])),
                "DATE" => time(|t| format!("{:04}-{:02}-{:02}", t[0], t[1], t[2])),
                "HOUR" => time(|t| format!("{:02}", t[3])),
                "MAKE" => meta.make.clone(),
                "MODEL" => meta.model.clone(),
                "LENS" => meta.lens.clone(),
                "GEO" => Some(if meta.position.is_some() { "geo" } else { "nogeo" }.into()),
                "PARENT" => os(src.parent().and_then(Path::file_name)),
                "BASENAME" => os(src.file_stem()),
                "HASH" => Some(hash.chars().take(8).collect()),
                _ => os(src.extension()),
            };
            out.push_str(&sanitize(value.as_deref().unwrap_or("")));
        }
        if self.append_ext {
            if let Some(ext) = os(src.extension()) {
                out.push('.');
                out.push_str(&sanitize(&ext));
            }
        }
        let mut path = PathBuf::from(out);
        if self.directory_only {
            path.push(src.file_name().unwrap_or_default());
        }
        path
    }
}

// 变量值中不允许出现路径分隔符等字符
fn sanitize(value: &str) -> String {
    let s: String = value
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let s = s.trim().trim_end_matches(['.', ' ']);
    if s.is_empty() { "unknown".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_validates() {
        let meta = Meta { taken: Some([2026, 3, 5, 1, 2, 3]), model: Some("A/B".into()), ..Meta::default() };
        let t = Template::parse("./D/[YEAR]_[MONTH]/[MODEL]/[[x]]_[BASENAME].[EXT]").unwrap();
        assert_eq!(t.render(Path::new("p/a.jpg"), &meta, ""), PathBuf::from("./D/2026_03/A_B/[x]_a.jpg"));
        assert_eq!(t.root(), PathBuf::from("./D/"));
        let base = Template::parse("out/[DATE]").unwrap();
        assert_eq!(base.render(Path::new("p/a.JPG"), &meta, ""), PathBuf::from("out/2026-03-05.JPG"));
        assert!(Template::parse("out/[NOPE]/").is_err());
    }
}
