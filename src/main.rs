mod interactive;

use locus::{
    args, help,
    pipeline::{run, undo, INTERRUPTED, RUNNING},
};
use std::{process::ExitCode, sync::atomic::Ordering};

fn main() -> ExitCode {
    let tokens: Vec<String> = std::env::args().skip(1).collect();
    if tokens.first().is_some_and(|t| t == "?") {
        return match help::print(&tokens[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("[ERROR] {e}");
                ExitCode::from(2)
            }
        };
    }
    // 执行中按 Ctrl+C 走回滚；交互模式等待输入时直接退出
    let handler = ctrlc::set_handler(|| {
        if RUNNING.load(Ordering::SeqCst) {
            INTERRUPTED.store(true, Ordering::SeqCst);
        } else {
            std::process::exit(130);
        }
    });
    if let Err(e) = handler {
        eprintln!("[ERROR] {e}");
        return ExitCode::from(2);
    }
    if tokens.is_empty() {
        interactive::run();
        return ExitCode::SUCCESS;
    }
    RUNNING.store(true, Ordering::SeqCst);
    let result = match tokens.as_slice() {
        [flag, path] if flag == "--undo" => undo(path),
        _ => args::parse(&tokens).map_err(Into::into).and_then(run),
    };
    match result {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => ExitCode::from(1),
        Err(e) => {
            eprintln!("[ERROR] {e}");
            ExitCode::from(2)
        }
    }
}
