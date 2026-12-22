// 交互模式：无参数启动（或双击 exe）时进入
// 逐行输入参数（后输入的覆盖先前的），空行执行，? 帮助，q 退出
use crate::{args, scan, template::Template, INTERRUPTED, RUNNING};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, IsTerminal, Write},
    sync::atomic::Ordering,
};

// (参数, 说明, 默认值)；默认值为 None 表示必需
const PARAMS: [(&str, &str, Option<&str>); 11] = [
    ("-i", "照片文件夹", None),
    ("-d", "输出文件夹或 .gdb", None),
    ("-n", "图层名", None),
    ("-m", "归档模板", Some("（不归档）")),
    ("-a", "归档动作", Some("copy")),
    ("-r", "递归", Some("y")),
    ("-cs", "输出坐标系", Some("EPSG:4326")),
    ("-e", "扩展名", Some("全部支持的格式")),
    ("-x", "排除（追加；-x \"\" 清空）", Some("（无）")),
    ("-o", "覆盖图层", Some("n")),
    ("-j", "线程数", Some("自动")),
];

#[derive(Default, Clone)]
struct Settings {
    values: BTreeMap<&'static str, String>,
    excludes: Vec<String>, // -x 逐次追加
    dry_run: bool,
}

impl Settings {
    /// 整行一起生效：任何一项有错，当前参数都保持不变
    fn apply(&mut self, tokens: &[String]) -> Result<(), String> {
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

    fn tokens(&self) -> Vec<String> {
        let mut t: Vec<String> = self.values.iter().flat_map(|(k, v)| [k.to_string(), v.clone()]).collect();
        t.extend(self.excludes.iter().flat_map(|x| ["-x".to_string(), x.clone()]));
        if self.dry_run {
            t.push("--dry-run".into());
        }
        t
    }

    fn draw(&self, status: &str) {
        println!("locus -i <照片文件夹> -d <输出> -n <图层名> [可选参数]    更多帮助请输入 ?\n");
        for (key, label, default) in PARAMS {
            let excluded = (key == "-x" && !self.excludes.is_empty()).then(|| self.excludes.join("  "));
            let shown = excluded.as_deref().or_else(|| self.values.get(key).map(String::as_str)).or(default).unwrap_or("【必需】");
            println!("  {key:<4} {shown}    # {label}");
        }
        println!("  --dry-run {}", if self.dry_run { "开（只预览）" } else { "关" });
        if !status.is_empty() {
            println!("\n{status}");
        }
        println!("\n回车：执行    --undo <日志>：撤销    q：退出");
        print!("\n> ");
        let _ = io::stdout().flush();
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

// 按空白拆分；双引号内可含空格，连写两个双引号表示字面双引号；反斜杠不转义
fn split_line(line: &str) -> Result<Vec<String>, String> {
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

fn read_line() -> Option<String> {
    let mut line = String::new();
    match io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_string()),
    }
}

fn pause() {
    if io::stdin().is_terminal() {
        print!("\n按回车返回参数界面……");
        let _ = io::stdout().flush();
        let _ = read_line();
    }
}

// 在终端里清屏重绘；Windows 用 cls，避免传统控制台不识别 ANSI 序列
fn clear_screen() {
    if !io::stdout().is_terminal() {
        return;
    }
    let _ = io::stdout().flush();
    if cfg!(windows) {
        let _ = std::process::Command::new("cmd").args(["/C", "cls"]).status();
    } else {
        print!("\x1b[2J\x1b[H");
    }
}

// 执行期间 Ctrl+C 触发回滚，而不是直接退出
fn guarded(job: impl FnOnce() -> Result<bool, Box<dyn std::error::Error>>) {
    INTERRUPTED.store(false, Ordering::SeqCst);
    RUNNING.store(true, Ordering::SeqCst);
    if let Err(e) = job() {
        eprintln!("[ERROR] {e}");
    }
    RUNNING.store(false, Ordering::SeqCst);
}

pub fn run() {
    let mut settings = Settings::default();
    let mut status = String::new();
    loop {
        clear_screen();
        settings.draw(&status);
        status.clear();
        let Some(line) = read_line() else { break };
        if ["q", "quit", "exit"].iter().any(|w| line.eq_ignore_ascii_case(w)) {
            break;
        }
        if line.is_empty() {
            match args::parse(&settings.tokens()) {
                Ok(a) => {
                    // move 会改动原始照片，执行前确认
                    if a.action == args::Action::Move && !a.dry_run {
                        print!("move 会移走原照片（可撤销）。确认执行？y/N > ");
                        let _ = io::stdout().flush();
                        if !read_line().is_some_and(|s| s.eq_ignore_ascii_case("y")) {
                            status = "已取消".into();
                            continue;
                        }
                    }
                    guarded(|| crate::run(a));
                    pause();
                }
                Err(e) => status = format!("[ERROR] {e}"),
            }
            continue;
        }
        let mut tokens = match split_line(&line) {
            Ok(t) => t,
            Err(e) => {
                status = format!("[ERROR] {e}");
                continue;
            }
        };
        // 整条命令粘贴进来时忽略程序名
        if tokens.first().is_some_and(|t| t.eq_ignore_ascii_case("locus") || t.eq_ignore_ascii_case("locus.exe")) {
            tokens.remove(0);
        }
        match tokens.as_slice() {
            [first, ..] if first == "?" => {
                clear_screen();
                print!("{}", args::HELP);
                pause();
            }
            [flag, path] if flag == "--undo" => {
                guarded(|| crate::undo(path));
                pause();
            }
            _ => {
                if let Err(e) = settings.apply(&tokens) {
                    status = format!("[ERROR] {e}");
                }
            }
        }
    }
}
