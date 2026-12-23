// Windows 特有行为。无论成功还是失败，照片都不能丢
#![cfg(windows)]
mod common;
use common::*;
use std::{fs, os::windows::fs::OpenOptionsExt};

const ARGS: [&str; 10] = ["-i", "in", "-d", "out", "-n", "p", "-m", "arc/", "-a", "move"];
const FILE_SHARE_READ: u32 = 1;

fn set_readonly(path: &std::path::Path, readonly: bool) {
    if let Ok(meta) = fs::metadata(path) {
        let mut permissions = meta.permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(path, permissions).unwrap();
    }
}

#[test]
fn moving_a_readonly_photo_is_all_or_nothing() {
    let d = Dir::new("readonly");
    photo(&d.path("in/a.jpg"), Some(28), 1);
    let original = fs::read(d.path("in/a.jpg")).unwrap();
    set_readonly(&d.path("in/a.jpg"), true);
    let code = run(&d, &ARGS).status.code();
    let kept = if code == Some(0) { d.path("arc/a.jpg") } else { d.path("in/a.jpg") };
    assert_eq!(fs::read(&kept).unwrap(), original, "退出码 {code:?}");
    set_readonly(&d.path("in/a.jpg"), false);
    set_readonly(&d.path("arc/a.jpg"), false);
}

#[test]
fn a_file_in_use_makes_the_whole_move_roll_back() {
    let d = Dir::new("inuse");
    photo(&d.path("in/a.jpg"), Some(28), 1);
    photo(&d.path("in/b.jpg"), Some(29), 2);
    // 允许别人读，但不允许删除
    let held = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(d.path("in/b.jpg")).unwrap();
    run_ok(&d, &ARGS, 2);
    assert!(d.path("in/a.jpg").exists() && d.path("in/b.jpg").exists());
    drop(held);
    // 释放后，未能回滚的部分应能在下次运行时清理干净
    run_ok(&d, &["-i", "in", "-d", "out", "-n", "q"], 0);
    assert_eq!(count(&d.path("arc"), "jpg"), 0);
    assert_eq!(count(&d.path("in"), "jpg"), 2);
}

#[test]
fn names_differing_only_in_case_do_not_collide() {
    let d = Dir::new("case");
    photo(&d.path("in/x/IMG.jpg"), Some(28), 1);
    photo(&d.path("in/y/img.jpg"), Some(29), 2);
    run_ok(&d, &ARGS, 0);
    assert_eq!(count(&d.path("arc"), "jpg"), 2);
}
