// 测试公用：临时目录、带 EXIF 的照片生成、运行 locus
#![allow(dead_code)]
use exif::{experimental::Writer, Field, In, Rational, Tag, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// 每个测试独立的临时目录，结束时删除
pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("locus_{}_{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p)
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    pub fn s(&self, rel: &str) -> String {
        self.path(rel).to_string_lossy().into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 生成只含 EXIF 的最小 JPEG；lat 为 None 表示没有坐标，seed 让内容互不相同
pub fn photo(path: &Path, lat: Option<u32>, seed: u32) {
    let field = |tag, value| Field { tag, ifd_num: In::PRIMARY, value };
    let text = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
    let dms = |d| Value::Rational([d, 0, 0].map(|n| Rational { num: n, denom: 1 }).to_vec());
    let mut fields = vec![
        field(Tag::Model, text(&format!("Cam{seed}"))),
        field(Tag::DateTimeOriginal, text("2026:11:23 13:22:54")),
    ];
    if let Some(lat) = lat {
        fields.extend([
            field(Tag::GPSLatitudeRef, text("N")),
            field(Tag::GPSLatitude, dms(lat)),
            field(Tag::GPSLongitudeRef, text("E")),
            field(Tag::GPSLongitude, dms(112)),
        ]);
    }
    let mut writer = Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut tiff = std::io::Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();
    let tiff = tiff.into_inner();
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
    jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
    jpeg.extend(b"Exif\0\0");
    jpeg.extend(tiff);
    jpeg.extend([0xFF, 0xD9]);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, jpeg).unwrap();
}

pub fn run(dir: &Dir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_locus")).args(args).env("LOCUS_PROGRESS", "off").current_dir(&dir.0).output().unwrap()
}

/// 运行并要求指定的退出码
pub fn run_ok(dir: &Dir, args: &[&str], code: i32) -> String {
    let out = run(dir, args);
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.status.code(), Some(code), "{args:?}\n{text}");
    text
}

/// 目录中以 prefix 开头、suffix 结尾的最新文件
pub fn find(dir: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().strip_prefix(prefix).is_some_and(|n| n.ends_with(suffix)))
        .collect();
    found.sort();
    found.pop().unwrap_or_else(|| panic!("找不到 {prefix}*{suffix}"))
}

/// 目录下指定扩展名的文件数
pub fn count(dir: &Path, ext: &str) -> usize {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| e.path())
        .map(|p| if p.is_dir() { count(&p, ext) } else { usize::from(p.extension().is_some_and(|e| e == ext)) })
        .sum()
}
