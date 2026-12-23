// 归档、预览、撤销、回滚
mod common;
use common::*;
use std::fs;

fn undo(d: &Dir, code: i32) {
    let journal = find(&d.path("out"), "p_", "_journal.jsonl");
    run_ok(d, &["--undo", &journal.to_string_lossy()], code);
}

// 两张照片，a 带附属文件，另有一份 a 的重复
fn sample(d: &Dir) {
    photo(&d.path("in/a.jpg"), Some(28), 1);
    photo(&d.path("in/b.jpg"), Some(29), 2);
    fs::write(d.path("in/a.xmp"), "xmp").unwrap();
    fs::create_dir_all(d.path("in/dup")).unwrap();
    fs::copy(d.path("in/a.jpg"), d.path("in/dup/a.jpg")).unwrap();
}

fn archive<'a>(template: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec!["-i", "in", "-d", "out", "-n", "p", "-m", template];
    v.extend_from_slice(extra);
    v
}

#[test]
fn copy_skips_duplicates_and_keeps_companions() {
    let d = Dir::new("copy");
    sample(&d);
    for name in ["p", "p_1"] {
        run_ok(&d, &archive("arc/[YEAR]/", &[]), 0);
        assert!(d.path(&format!("out/{name}.shp")).exists());
        assert_eq!((count(&d.path("arc"), "jpg"), count(&d.path("arc"), "xmp")), (2, 1));
    }
    assert_eq!(count(&d.path("in"), "jpg"), 3);
}

#[test]
fn name_conflicts_get_numbered() {
    let d = Dir::new("number");
    sample(&d);
    run_ok(&d, &archive("arc/[DATE]", &[]), 0);
    assert!(d.path("arc/2026-11-23.jpg").exists() && d.path("arc/2026-11-23_1.jpg").exists());
}

#[test]
fn dry_run_only_writes_the_plan() {
    let d = Dir::new("dry");
    sample(&d);
    run_ok(&d, &archive("arc/", &["-a", "move", "--dry-run"]), 0);
    assert!(find(&d.0, "p_", "_plan.csv").exists());
    assert!(!d.path("arc").exists() && !d.path("out").exists());
    assert_eq!(count(&d.path("in"), "jpg"), 3);
}

#[test]
fn move_keeps_duplicate_and_can_be_undone() {
    let d = Dir::new("move");
    sample(&d);
    run_ok(&d, &archive("arc/", &["-a", "move"]), 0);
    assert_eq!(count(&d.path("in"), "jpg"), 1);
    undo(&d, 0);
    assert_eq!((count(&d.path("in"), "jpg"), count(&d.path("in"), "xmp")), (3, 1));
    assert_eq!(count(&d.path("arc"), "jpg"), 0);
    assert!(!d.path("out/p.shp").exists());
}

#[test]
fn undo_keeps_files_changed_afterwards() {
    let d = Dir::new("changed");
    sample(&d);
    run_ok(&d, &archive("arc/", &[]), 0);
    fs::write(d.path("arc/b.jpg"), "edited").unwrap();
    undo(&d, 1);
    assert_eq!(fs::read_to_string(d.path("arc/b.jpg")).unwrap(), "edited");
    assert!(!d.path("arc/a.jpg").exists());
}

#[test]
fn hardlink_and_undo() {
    let d = Dir::new("link");
    sample(&d);
    run_ok(&d, &archive("arc/", &["-a", "hardlink"]), 0);
    assert_eq!(count(&d.path("arc"), "jpg"), 2);
    undo(&d, 0);
    assert_eq!((count(&d.path("in"), "jpg"), count(&d.path("arc"), "jpg")), (3, 0));
}

#[test]
fn layer_failure_rolls_back_the_move() {
    let d = Dir::new("rollback");
    sample(&d);
    fs::write(d.path("broken.gdb"), "not a gdb").unwrap();
    run_ok(&d, &["-i", "in", "-d", "broken.gdb", "-n", "p", "-o", "y", "-m", "arc/", "-a", "move"], 2);
    assert_eq!((count(&d.path("in"), "jpg"), count(&d.path("in"), "xmp")), (3, 1));
    assert!(!d.path("arc").exists());
}

#[test]
fn interrupted_run_is_rolled_back_next_time() {
    let d = Dir::new("recover");
    sample(&d);
    run_ok(&d, &archive("arc/", &["-a", "move"]), 0);
    // 去掉提交标记，模拟运行中途被杀
    let journal = find(&d.path("out"), "p_", "_journal.jsonl");
    let text = fs::read_to_string(&journal).unwrap();
    let kept: String = text.lines().filter(|l| !l.contains("\"Commit\"")).map(|l| format!("{l}\n")).collect();
    fs::write(&journal, kept).unwrap();
    let text = run_ok(&d, &["-i", "in", "-d", "out", "-n", "q"], 0);
    assert!(text.contains("正在回滚"), "{text}");
    assert_eq!(count(&d.path("in"), "jpg"), 3);
    assert_eq!(count(&d.path("arc"), "jpg"), 0);
}

#[test]
fn identical_photos_give_one_point_and_one_copy() {
    let d = Dir::new("dedup");
    sample(&d);
    fs::copy(d.path("in/b.jpg"), d.path("in/dup/renamed.jpg")).unwrap();
    let text = run_ok(&d, &archive("arc/[BASENAME].[EXT]", &[]), 0);
    assert!(text.contains("内容重复 2 张"), "{text}");
    assert_eq!(count(&d.path("arc"), "jpg"), 2);
    assert!(!d.path("arc/renamed.jpg").exists());
    let ds = gdal::Dataset::open(d.path("out/p.shp")).unwrap();
    assert_eq!(gdal::vector::LayerAccess::feature_count(&ds.layer(0).unwrap()), 2);
}

#[test]
fn only_supported_formats_are_archived() {
    let d = Dir::new("formats");
    photo(&d.path("in/a.jpg"), Some(28), 1);
    for name in ["a.cr3", "a.mp4", "a.cr2", "a.aae", "alone.xmp", "alone.mov"] {
        fs::write(d.path("in").join(name), name).unwrap();
    }
    run_ok(&d, &archive("arc/", &["-e", "jpg", "-a", "move"]), 0);
    assert!(d.path("arc/a.jpg").exists() && d.path("arc/a.aae").exists());
    for name in ["a.cr3", "a.mp4", "a.cr2", "alone.xmp", "alone.mov"] {
        assert!(d.path("in").join(name).exists(), "{name} 应原位保留");
    }
}

#[test]
fn each_run_keeps_its_own_journal_and_old_undo_spares_newer_layer() {
    let d = Dir::new("stamps");
    photo(&d.path("in/a.jpg"), Some(28), 1);
    let args = ["-i", "in", "-d", "out", "-n", "p", "-o", "y"];
    run_ok(&d, &args, 0);
    let first = find(&d.path("out"), "p_", "_journal.jsonl");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    run_ok(&d, &args, 0);
    assert_ne!(find(&d.path("out"), "p_", "_journal.jsonl"), first);
    let text = run_ok(&d, &["--undo", &first.to_string_lossy()], 0);
    assert!(text.contains("后来的运行"), "{text}");
    assert!(d.path("out/p.shp").exists());
}

#[test]
fn existing_gdb_keeps_old_layers_and_undo_removes_only_the_new_one() {
    let d = Dir::new("gdbundo");
    photo(&d.path("in/a.jpg"), Some(28), 1);
    run_ok(&d, &["-i", "in", "-d", "o.gdb", "-n", "first"], 0);
    run_ok(&d, &["-i", "in", "-d", "o.gdb", "-n", "second"], 0);
    let journal = find(&d.0, "second_", "_journal.jsonl");
    run_ok(&d, &["--undo", &journal.to_string_lossy()], 0);
    let ds = gdal::Dataset::open(d.path("o.gdb")).unwrap();
    let names: Vec<String> = ds.layers().map(|l| gdal::vector::LayerAccess::name(&l)).collect();
    assert_eq!(names, ["first"]);
    assert!(!d.path("o.gdb/.ogrtransaction_backup").exists());
}
