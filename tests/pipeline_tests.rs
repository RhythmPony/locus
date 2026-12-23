// 端到端测试：扫描、图层、报告
mod common;
use common::*;
use gdal::{vector::LayerAccess, Dataset};
use std::fs;

fn points(path: &std::path::Path, layer: &str) -> u64 {
    let ds = Dataset::open(path).unwrap();
    let count = ds.layer_by_name(layer).unwrap().feature_count();
    count
}

fn layer_fields(d: &Dir) -> Vec<String> {
    let ds = Dataset::open(d.path("out/p.shp")).unwrap();
    let layer = ds.layer(0).unwrap();
    let names = layer.defn().fields().map(|f| f.name()).collect();
    names
}

fn sample(d: &Dir) {
    photo(&d.path("in/a.jpg"), Some(28), 1);
    photo(&d.path("in/sub/b.jpg"), Some(29), 2);
    photo(&d.path("in/sub/c.jpg"), None, 3);
}

#[test]
fn every_geotagged_photo_becomes_a_point() {
    let d = Dir::new("shp");
    sample(&d);
    run_ok(&d, &["-i", "in", "-d", "out", "-n", "p"], 0);
    assert_eq!(points(&d.path("out/p.shp"), "p"), 2);
    let report = fs::read_to_string(find(&d.path("out"), "p_", "_report.csv")).unwrap();
    assert!(report.starts_with('\u{feff}'));
    assert_eq!(report.lines().count(), 4);
}

#[test]
fn gdb_output_with_projected_crs_and_layer_numbering() {
    let d = Dir::new("gdb");
    sample(&d);
    for _ in 0..2 {
        run_ok(&d, &["-i", "in", "-d", "db/out.gdb", "-n", "p", "-cs", "32649"], 0);
    }
    assert_eq!(points(&d.path("db/out.gdb"), "p"), 2);
    assert_eq!(points(&d.path("db/out.gdb"), "p_1"), 2);
    assert!(find(&d.path("db"), "p_", "_report.csv").exists());
}

#[test]
fn recursion_and_excludes() {
    let d = Dir::new("scan");
    sample(&d);
    run_ok(&d, &["-i", "in", "-d", "out", "-n", "top", "-r", "n"], 0);
    assert_eq!(points(&d.path("out/top.shp"), "top"), 1);
    run_ok(&d, &["-i", "in", "-d", "out", "-n", "ex", "-x", "a*.jpg"], 0);
    assert_eq!(points(&d.path("out/ex.shp"), "ex"), 1);
}

#[test]
fn long_chinese_path_continues_in_extra_field() {
    let d = Dir::new("long");
    let rel = format!("in/{}/{}/a.jpg", "很长的目录名称".repeat(6), "用于测试续写".repeat(7));
    photo(&d.path(&rel), Some(28), 1);
    let text = run_ok(&d, &["-i", "in", "-d", "out", "-n", "p"], 0);
    assert!(text.contains("SRC_PATH2"), "{text}");
    let ds = Dataset::open(d.path("out/p.shp")).unwrap();
    let mut layer = ds.layer(0).unwrap();
    let feature = layer.features().next().unwrap();
    // 按字段名取值；字段不存在时视为空
    let names: Vec<String> = layer_fields(&d);
    let value = |name: &str| {
        let index = names.iter().position(|n| n == name);
        index.and_then(|i| feature.field_as_string(i).unwrap()).unwrap_or_default()
    };
    let full = value("SRC_PATH") + &value("SRC_PATH2") + &value("SRC_PATH3");
    assert!(full.replace('\\', "/").ends_with(&rel), "{full}");
}

#[test]
fn broken_photo_is_reported_but_does_not_stop_the_batch() {
    let d = Dir::new("broken");
    photo(&d.path("in/a.jpg"), Some(28), 1);
    fs::write(d.path("in/bad.jpg"), "junk").unwrap();
    run_ok(&d, &["-i", "in", "-d", "out", "-n", "p"], 1);
    assert_eq!(points(&d.path("out/p.shp"), "p"), 1);
}
