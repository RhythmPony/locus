// 归档进度条：在同一行原地刷新，如 归档 ■■■■□□□□ [5/10]
// 输出被重定向时（批处理写日志）仍显示在控制台上，日志里不会出现进度字符
use std::{
    fs::{File, OpenOptions},
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};

// 方块在中文控制台占 2 列，20 格加计数不会超过 80 列；一旦换行，\r 就无法原地刷新
const CELLS: usize = 20;

enum Target {
    Stderr,
    Console(File),
}

pub struct Progress {
    target: Option<Target>,
    total: usize,
    done: usize,
    drawn_at: Instant,
}

fn target() -> Option<Target> {
    if std::env::var_os("LOCUS_PROGRESS").is_some_and(|v| v == "off") {
        return None;
    }
    if io::stderr().is_terminal() {
        return Some(Target::Stderr);
    }
    let device = if cfg!(windows) { "CONOUT$" } else { "/dev/tty" };
    OpenOptions::new().read(true).write(true).open(device).ok().map(Target::Console)
}

pub fn bar(done: usize, total: usize) -> String {
    let filled = done * CELLS / total.max(1);
    format!("归档 {}{} [{done}/{total}]", "■".repeat(filled), "□".repeat(CELLS - filled))
}

// 直接打开的控制台要用 WriteConsoleW，否则中文和方块会按代码页显示成乱码
#[cfg(windows)]
fn write_console(file: &mut File, text: &str) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn WriteConsoleW(
            handle: *mut std::ffi::c_void,
            buffer: *const u16,
            length: u32,
            written: *mut u32,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut written = 0;
    // SAFETY: 句柄在 file 存活期间有效，缓冲区长度与传入的长度一致
    unsafe {
        WriteConsoleW(file.as_raw_handle().cast(), wide.as_ptr(), wide.len() as u32, &mut written, std::ptr::null_mut());
    }
}

#[cfg(not(windows))]
fn write_console(file: &mut File, text: &str) {
    let _ = file.write_all(text.as_bytes());
}

impl Progress {
    pub fn new(total: usize) -> Self {
        let mut p = Self { target: (total > 0).then(target).flatten(), total, done: 0, drawn_at: Instant::now() };
        p.draw();
        p
    }

    /// 完成一项；刷新间隔不小于 100 毫秒，最后一项总是刷新
    pub fn tick(&mut self) {
        self.done += 1;
        if self.done == self.total || self.drawn_at.elapsed() >= Duration::from_millis(100) {
            self.draw();
        }
    }

    fn write(&mut self, text: &str) {
        match &mut self.target {
            Some(Target::Stderr) => {
                let _ = write!(io::stderr(), "{text}");
                let _ = io::stderr().flush();
            }
            Some(Target::Console(file)) => write_console(file, text),
            None => {}
        }
    }

    fn draw(&mut self) {
        self.drawn_at = Instant::now();
        let line = format!("\r{}", bar(self.done, self.total));
        self.write(&line);
    }
}

// 结束、出错或中断时都换行，后续输出不会接在进度条后面
impl Drop for Progress {
    fn drop(&mut self) {
        if self.total > 0 {
            self.draw();
            self.write("\n");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bar_fills_in_proportion() {
        assert_eq!(super::bar(0, 4), format!("归档 {} [0/4]", "□".repeat(20)));
        assert_eq!(super::bar(1, 4), format!("归档 {}{} [1/4]", "■".repeat(5), "□".repeat(15)));
        assert_eq!(super::bar(4, 4), format!("归档 {} [4/4]", "■".repeat(20)));
    }
}
