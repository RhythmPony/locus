// 交互模式：无参数启动（或双击 exe）时进入
// 逐行输入参数（后输入的覆盖先前的），空行执行，? 帮助，q 退出
use locus::{
    args, help,
    pipeline::{self, INTERRUPTED, RUNNING},
    settings::{split_line, Settings},
};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    sync::atomic::Ordering,
};

fn draw(settings: &Settings, status: &str) {
    println!("{}\n更多帮助请输入?\n", help::usage_line());
    println!("{}", settings.describe());
    if !status.is_empty() {
        println!("{status}");
    }
    let missing = settings.missing_required();
    if missing.is_empty() {
        println!("参数已齐全：直接按回车开始执行，或继续输入参数修改（后输入的覆盖先前的）。");
    } else {
        println!("还需要输入：{}（继续输入参数，后输入的覆盖先前的）", missing.join(" "));
    }
    println!("回车：开始执行    ?：帮助    q：退出    --undo <日志>：撤销");
    print!("\n> ");
    let _ = io::stdout().flush();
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
        draw(&settings, &status);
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
                    guarded(|| pipeline::run(a));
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
            [first, names @ ..] if first == "?" => {
                clear_screen();
                if let Err(e) = help::print(names) {
                    eprintln!("[ERROR] {e}");
                }
                pause();
            }
            [flag, path] if flag == "--undo" => {
                guarded(|| pipeline::undo(path));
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
