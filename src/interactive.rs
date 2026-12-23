// 交互模式：双击 exe 或在终端中运行时进入；命令行参数视为输入的第一行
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

fn draw(settings: &Settings, last: &str, status: &str) {
    println!("{}\n更多帮助请输入?\n", help::usage_line());
    println!("{}", settings.describe());
    if !last.is_empty() {
        println!("{last}");
    }
    if !status.is_empty() {
        println!("{status}");
    }
    let missing = settings.missing_required();
    if missing.is_empty() {
        println!("参数已齐全：按回车开始执行，或继续输入参数修改（后输入的覆盖先前的）。");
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

// 执行一次任务并显示结果，返回结果摘要；执行期间 Ctrl+C 触发回滚，而不是直接退出
fn execute(title: &str, job: impl FnOnce() -> Result<bool, Box<dyn std::error::Error>>) -> String {
    INTERRUPTED.store(false, Ordering::SeqCst);
    RUNNING.store(true, Ordering::SeqCst);
    let outcome = match job() {
        Ok(false) => "成功",
        Ok(true) => "完成，但有个别文件出错或未能撤销",
        Err(e) => {
            eprintln!("[ERROR] {e}");
            "失败"
        }
    };
    RUNNING.store(false, Ordering::SeqCst);
    let summary = format!("上一次执行结果：{outcome}（{title}）");
    println!("\n{summary}");
    pause();
    summary
}

pub fn run(initial: Vec<String>) {
    let mut settings = Settings::default();
    let (mut last, mut status) = (String::new(), String::new());
    // 命令行参数作为第一行输入处理
    let mut pending = Some(initial).filter(|t| !t.is_empty());
    loop {
        let mut tokens = match pending.take() {
            Some(t) => t,
            None => {
                clear_screen();
                draw(&settings, &last, &status);
                status.clear();
                let Some(line) = read_line() else { break };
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
                            let title = format!("图层 {}{}", a.name, if a.dry_run { "，仅预览" } else { "" });
                            last = execute(&title, || pipeline::run(a));
                        }
                        Err(e) => status = format!("[ERROR] {e}"),
                    }
                    continue;
                }
                match split_line(&line) {
                    Ok(t) => t,
                    Err(e) => {
                        status = format!("[ERROR] {e}");
                        continue;
                    }
                }
            }
        };
        // 整条命令粘贴进来时忽略程序名
        if tokens.first().is_some_and(|t| t.eq_ignore_ascii_case("locus") || t.eq_ignore_ascii_case("locus.exe")) {
            tokens.remove(0);
        }
        match tokens.as_slice() {
            [word] if ["q", "quit", "exit"].iter().any(|w| word.eq_ignore_ascii_case(w)) => break,
            [first, names @ ..] if first == "?" => {
                clear_screen();
                if let Err(e) = help::print(names) {
                    eprintln!("[ERROR] {e}");
                }
                pause();
            }
            [flag, path] if flag == "--undo" => {
                last = execute(&format!("撤销 {path}"), || pipeline::undo(path));
            }
            _ => {
                if let Err(e) = settings.apply(&tokens) {
                    status = format!("[ERROR] {e}");
                }
            }
        }
    }
}
