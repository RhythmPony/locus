// 写出 Shapefile / File GDB 点图层
use crate::pipeline::Record;
use gdal::{
    spatial_ref::{AxisMappingStrategy, CoordTransform, SpatialRef},
    vector::{Feature, FieldDefn, Geometry, LayerAccess, LayerOptions, OGRFieldType, OGRwkbGeometryType},
    Dataset, DatasetOptions, DriverManager, GdalOpenFlags,
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

type Res<T> = Result<T, Box<dyn Error>>;
const DBF_MAX: usize = 254;
const SHP_EXTS: [&str; 8] = ["shp", "shx", "dbf", "prj", "cpg", "sbn", "sbx", "qix"];

/// 一次图层写入涉及的改动，记录在操作日志中
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct LayerChange {
    pub dir: PathBuf,
    pub name: String,
    pub existed: bool,   // 输出目录 / gdb 运行前是否已存在
    pub replaced: bool,  // 是否覆盖了同名图层
    #[serde(default)]
    pub files: Vec<String>, // GDB 写入前的文件清单
    #[serde(default)]
    pub time: u64, // 写入时间（纳秒），用于判断先后
}

// GDAL 事务的备份目录：进程中途被杀时会留下
const TX_BACKUP: &str = ".ogrtransaction_backup";

impl LayerChange {
    pub fn inspect(dir: &Path, name: &str) -> Res<Self> {
        let existed = dir.exists();
        let replaced = existed && fingerprint(dir, name).is_ok();
        let mut files = Vec::new();
        if existed && is_gdb(dir) {
            if dir.join(TX_BACKUP).exists() {
                return Err(format!("{} 中有上次未清理的事务备份，请先处理：{TX_BACKUP}", dir.display()).into());
            }
            for entry in fs::read_dir(dir)? {
                files.push(entry?.file_name().to_string_lossy().into_owned());
            }
        }
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos() as u64;
        Ok(Self { dir: dir.into(), name: name.into(), existed, replaced, files, time })
    }

    fn backup_path(&self) -> PathBuf {
        self.dir.join(format!(".locus-bak-{}", self.name))
    }

    /// 覆盖 Shapefile 前备份同名文件；GDB 由事务保护，无需备份
    pub fn backup(&self) -> Res<()> {
        if is_gdb(&self.dir) || !self.replaced {
            return Ok(());
        }
        let to = self.backup_path();
        fs::create_dir(&to)?;
        for ext in SHP_EXTS {
            let file = format!("{}.{ext}", self.name);
            if self.dir.join(&file).exists() {
                fs::copy(self.dir.join(&file), to.join(&file))?;
            }
        }
        Ok(())
    }

    pub fn discard_backup(&self) {
        if !is_gdb(&self.dir) {
            let _ = fs::remove_dir_all(self.backup_path());
        }
    }

    fn remove_shp(&self) -> Res<()> {
        for ext in SHP_EXTS {
            let file = self.dir.join(format!("{}.{ext}", self.name));
            if file.exists() {
                fs::remove_file(file)?;
            }
        }
        Ok(())
    }

    /// 运行失败或中断：恢复到写入前。可重复执行
    pub fn rollback(&self, backup_done: bool) -> Res<()> {
        if is_gdb(&self.dir) {
            return self.rollback_gdb();
        }
        let backup = self.backup_path();
        if self.replaced && !backup_done {
            // 备份未完成说明图层还没被改动
            if backup.exists() {
                fs::remove_dir_all(backup)?;
            }
        } else if !self.replaced {
            self.remove_shp()?;
        } else if backup.exists() {
            self.remove_shp()?;
            for entry in fs::read_dir(&backup)? {
                let entry = entry?;
                fs::copy(entry.path(), self.dir.join(entry.file_name()))?;
            }
            fs::remove_dir_all(backup)?;
        }
        Ok(())
    }

    fn rollback_gdb(&self) -> Res<()> {
        if !self.existed {
            if self.dir.exists() {
                fs::remove_dir_all(&self.dir)?;
            }
            return Ok(());
        }
        let backup = self.dir.join(TX_BACKUP);
        if backup.is_dir() {
            // 事务中途被杀。先留一份现场，再按事务备份还原
            let mut keep = self.dir.clone().into_os_string();
            keep.push(format!(".locus-crash-{}", self.time));
            let keep = PathBuf::from(keep);
            if !keep.exists() {
                copy_dir(&self.dir, &keep)?;
            }
            for entry in fs::read_dir(&backup)? {
                let entry = entry?;
                if self.files.iter().any(|f| entry.file_name() == f.as_str()) {
                    fs::copy(entry.path(), self.dir.join(entry.file_name()))?;
                }
            }
            for entry in fs::read_dir(&self.dir)? {
                let entry = entry?;
                if entry.file_type()?.is_file() && !self.files.iter().any(|f| entry.file_name() == f.as_str()) {
                    fs::remove_file(entry.path())?;
                }
            }
            fs::remove_dir_all(backup)?;
            eprintln!("提示：已按事务备份还原 {}；确认无误后可删除 {}", self.dir.display(), keep.display());
        } else if !self.replaced {
            // 事务已提交但运行没有完成：删掉本次新增的图层（没写进去就什么都不做）
            if fingerprint(&self.dir, &self.name).is_ok() {
                self.delete_gdb_layer()?;
            }
        } else {
            eprintln!("提示：请检查图层 {}；如果新图层已经写入，被覆盖的旧图层无法恢复", self.name);
        }
        Ok(())
    }

    fn delete_gdb_layer(&self) -> Res<usize> {
        let mut ds = open_update(&self.dir)?;
        let index = ds.layers().position(|l| l.name() == self.name);
        if let Some(i) = index {
            ds.delete_layer(i)?;
        }
        let left = ds.layer_count();
        ds.close()?;
        Ok(left)
    }

    /// 成功运行之后的手动撤销：只删除本次写入且未被改动的图层
    pub fn undo(&self, expected: Option<&str>) -> Res<()> {
        self.discard_backup();
        let Some(expected) = expected else { return Ok(()) };
        let Ok(current) = fingerprint(&self.dir, &self.name) else { return Ok(()) };
        if current != expected {
            return Err(format!("图层 {} 在运行后发生过变化，保留不动", self.name).into());
        }
        if self.replaced {
            eprintln!("提示：当时覆盖的旧图层 {} 无法恢复", self.name);
        }
        if is_gdb(&self.dir) {
            if self.delete_gdb_layer()? == 0 && !self.existed {
                fs::remove_dir_all(&self.dir)?;
            }
        } else {
            self.remove_shp()?;
        }
        Ok(())
    }
}

/// 用于判断图层在运行后是否被改动
pub fn fingerprint(dir: &Path, name: &str) -> Res<String> {
    if is_gdb(dir) {
        let ds = Dataset::open(dir)?;
        let layer = ds.layer_by_name(name)?;
        Ok(format!("{} {:?}", layer.feature_count(), layer.try_get_extent()?.map(|e| (e.MinX, e.MinY, e.MaxX, e.MaxY))))
    } else {
        let mut all = crate::archive::hash(&dir.join(format!("{name}.shp")))?;
        all += &crate::archive::hash(&dir.join(format!("{name}.dbf")))?;
        Ok(all)
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn open_update(dir: &Path) -> Res<Dataset> {
    let options = DatasetOptions {
        open_flags: GdalOpenFlags::GDAL_OF_UPDATE | GdalOpenFlags::GDAL_OF_VECTOR,
        ..Default::default()
    };
    Ok(Dataset::open_ex(dir, options)?)
}

pub fn is_gdb(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gdb"))
}

/// 优先使用 exe 旁边的 share/proj9，其次环境变量
pub fn configure_proj() -> Res<()> {
    let dir = std::env::current_exe()?.parent().map(|p| p.join("share").join("proj9"));
    if let Some(dir) = dir.filter(|d| d.join("proj.db").is_file()) {
        for key in ["PROJ_DATA", "PROJ_LIB"] {
            gdal::config::set_config_option(key, &dir.to_string_lossy())?;
        }
    }
    Ok(())
}

pub fn spatial_ref(definition: &str) -> Res<SpatialRef> {
    let d = definition.trim();
    let full = match d.to_ascii_uppercase().as_str() {
        "WGS84" => "EPSG:4326".into(),
        "CGCS2000" => "EPSG:4490".into(),
        _ if !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) => format!("EPSG:{d}"),
        _ => d.to_string(),
    };
    let mut srs = SpatialRef::from_definition(&full).map_err(|e| format!("无法识别坐标系 {d}：{e}"))?;
    srs.set_axis_mapping_strategy(AxisMappingStrategy::TraditionalGisOrder);
    Ok(srs)
}

/// 不覆盖时，图层重名则追加序号
pub fn resolve_name(dir: &Path, name: &str, overwrite: bool) -> Res<String> {
    if overwrite {
        return Ok(name.into());
    }
    let gdb = if is_gdb(dir) && dir.exists() { Some(Dataset::open(dir)?) } else { None };
    (0..10000)
        .map(|n| if n == 0 { name.to_string() } else { format!("{name}_{n}") })
        .find(|c| {
            let layer = match &gdb {
                Some(ds) => ds.layers().any(|l| l.name().eq_ignore_ascii_case(c)),
                None => !is_gdb(dir) && SHP_EXTS.iter().any(|e| dir.join(format!("{c}.{e}")).exists()),
            };
            !layer
        })
        .ok_or_else(|| "找不到可用的图层名".into())
}

/// 按字节上限分段，不切开字符
pub fn chunks(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while rest.len() > DBF_MAX {
        let cut = (0..=DBF_MAX).rev().find(|&i| rest.is_char_boundary(i)).unwrap_or(0);
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    out.push(rest);
    out
}

enum Cell<'a> {
    Text(Option<&'a str>),
    Real(Option<f64>),
    Int(Option<i32>),
}

fn row<'a>(r: &'a Record, src: usize, new: usize, shp: bool) -> Vec<(String, Cell<'a>)> {
    let mut cells = Vec::new();
    // 路径字段：SHP 超长时续写到 SRC_PATH2、SRC_PATH3 …
    for (base, value, count) in [("SRC_PATH", Some(r.source_text.as_str()), src), ("NEW_PATH", r.new_text.as_deref(), new)] {
        let parts = value.map(|v| if shp { chunks(v) } else { vec![v] }).unwrap_or_default();
        for i in 0..count {
            let name = if i == 0 { base.to_string() } else { format!("{base}{}", i + 1) };
            cells.push((name, Cell::Text(parts.get(i).copied())));
        }
    }
    let m = &r.meta;
    let text = |v: &'a Option<String>| Cell::Text(v.as_deref().map(|s| if shp { chunks(s)[0] } else { s }));
    let rest = [
        ("FILE_NAME", text(&r.file_name)),
        ("TAKEN_AT", text(&r.taken_text)),
        ("TZ_OFFSET", text(&m.tz)),
        ("MAKE", text(&m.make)),
        ("MODEL", text(&m.model)),
        ("LENS", text(&m.lens)),
        ("LNG", Cell::Real(m.position.map(|p| p.0))),
        ("LAT", Cell::Real(m.position.map(|p| p.1))),
        ("ALT", Cell::Real(m.altitude)),
        ("DIRECTION", Cell::Real(m.direction)),
        ("FOCAL_MM", Cell::Real(m.focal)),
        ("F_NUMBER", Cell::Real(m.f_number)),
        ("EXPOSURE", text(&m.exposure)),
        ("ISO", Cell::Int(m.iso)),
        ("WIDTH", Cell::Int(m.width)),
        ("HEIGHT", Cell::Int(m.height)),
    ];
    cells.extend(rest.map(|(n, c)| (n.to_string(), c)));
    cells
}

/// 写出有坐标的记录；返回因超长而分段的记录数
pub fn write(
    dir: &Path,
    name: &str,
    records: &[&Record],
    target: &SpatialRef,
    before_commit: impl Fn() -> Res<()>,
) -> Res<usize> {
    let shp = !is_gdb(dir);
    let count = |s: &str| if shp { chunks(s).len() } else { 1 };
    let src_n = records.iter().map(|r| count(&r.source_text)).max().unwrap_or(1);
    let new_n = records.iter().filter_map(|r| r.new_text.as_deref()).map(count).max().unwrap_or(0);
    let split = records
        .iter()
        .filter(|r| count(&r.source_text) > 1 || r.new_text.as_deref().is_some_and(|s| count(s) > 1))
        .count();

    // 先完成坐标转换，出错时不动已有图层
    let transform = CoordTransform::new(&spatial_ref("EPSG:4326")?, target)?;
    let mut points = Vec::new();
    for r in records {
        let (x, y) = r.meta.position.ok_or("记录缺少坐标")?;
        let (mut xs, mut ys) = ([x], [y]);
        transform.transform_coords(&mut xs, &mut ys, &mut [])?;
        points.push((xs[0], ys[0]));
    }

    let existing_gdb = !shp && dir.exists();
    let mut ds = if shp {
        fs::create_dir_all(dir)?;
        for ext in SHP_EXTS {
            let file = dir.join(format!("{name}.{ext}"));
            if file.exists() {
                fs::remove_file(file)?;
            }
        }
        DriverManager::get_driver_by_name("ESRI Shapefile")?.create_vector_only(dir.join(format!("{name}.shp")))?
    } else if existing_gdb {
        open_update(dir)?
    } else {
        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        DriverManager::get_driver_by_name("OpenFileGDB")?.create_vector_only(dir)?
    };
    // 已有的 GDB 在事务中修改：出错时事务随丢弃而回滚
    if existing_gdb {
        let mut tx = ds.start_transaction()?;
        let existing = tx.layers().position(|l| l.name().eq_ignore_ascii_case(name));
        if let Some(i) = existing {
            tx.delete_layer(i)?;
        }
        fill(&mut tx, name, records, &points, target, (src_n, new_n), shp)?;
        before_commit()?;
        tx.commit()?;
    } else {
        fill(&mut ds, name, records, &points, target, (src_n, new_n), shp)?;
        before_commit()?;
    }
    ds.close()?;
    Ok(split)
}

fn fill(
    ds: &mut Dataset,
    name: &str,
    records: &[&Record],
    points: &[(f64, f64)],
    target: &SpatialRef,
    (src_n, new_n): (usize, usize),
    shp: bool,
) -> Res<()> {
    let utf8: &[&str] = &["ENCODING=UTF-8"];
    let layer = ds.create_layer(LayerOptions {
        name,
        srs: Some(target),
        ty: OGRwkbGeometryType::wkbPoint,
        options: shp.then_some(utf8),
    })?;
    let Some(first) = records.first() else { return Ok(()) };
    for (field, cell) in row(first, src_n, new_n, shp) {
        let kind = match cell {
            Cell::Text(_) => OGRFieldType::OFTString,
            Cell::Real(_) => OGRFieldType::OFTReal,
            Cell::Int(_) => OGRFieldType::OFTInteger,
        };
        let defn = FieldDefn::new(&field, kind)?;
        if shp && matches!(cell, Cell::Text(_)) {
            defn.set_width(DBF_MAX as i32);
        }
        defn.add_to_layer(&layer)?;
    }
    for (r, &(x, y)) in records.iter().zip(points) {
        let mut feature = Feature::new(layer.defn())?;
        for (i, (_, cell)) in row(r, src_n, new_n, shp).into_iter().enumerate() {
            match cell {
                Cell::Text(Some(v)) => feature.set_field_string(i, v)?,
                Cell::Real(Some(v)) => feature.set_field_double(i, v)?,
                Cell::Int(Some(v)) => feature.set_field_integer(i, v)?,
                _ => {}
            }
        }
        let mut point = Geometry::empty(OGRwkbGeometryType::wkbPoint)?;
        point.set_point_2d(0, (x, y));
        feature.set_geometry(point)?;
        feature.create(&layer)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn chunks_keep_characters_whole() {
        let s = "中".repeat(200);
        let parts = super::chunks(&s);
        assert!(parts.iter().all(|p| p.len() <= 254));
        assert_eq!(parts.concat(), s);
    }
}
