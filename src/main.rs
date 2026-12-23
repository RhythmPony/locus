mod interactive;

use locus::{
    args, help,
    pipeline::{run, undo, INTERRUPTED, RUNNING},
};
use std::{io::IsTerminal, process::ExitCode, sync::atomic::Ordering};

fn main() -> ExitCode {
    let tokens: Vec<String> = std::env::args().skip(1).collect();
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
    // 在终端里（双击或 cmd 调用）一律进入交互界面，命令行参数等同于输入的第一行；
    // 带参数且标准输入不是终端（脚本、计划任务、管道）时直接执行，以退出码返回结果
    if tokens.is_empty() || std::io::stdin().is_terminal() {
        interactive::run(tokens);
        return ExitCode::SUCCESS;
    }
    batch(&tokens)
}

fn batch(tokens: &[String]) -> ExitCode {
    RUNNING.store(true, Ordering::SeqCst);
    let result = match tokens {
        [first, names @ ..] if first == "?" => help::print(names).map(|()| false).map_err(Into::into),
        [flag, path] if flag == "--undo" => undo(path),
        _ => args::parse(tokens).map_err(Into::into).and_then(run),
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
