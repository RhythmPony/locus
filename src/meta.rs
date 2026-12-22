// 读取单张照片的 EXIF
use exif::{Exif, In, Reader, Tag, Value};
use std::{fs::File, io::BufReader, path::Path};

#[derive(Default, Clone)]
pub struct Meta {
    pub taken: Option<[u32; 6]>, // 年月日时分秒
    pub tz: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub position: Option<(f64, f64)>, // (经度, 纬度)，WGS84
    pub altitude: Option<f64>,
    pub direction: Option<f64>,
    pub focal: Option<f64>,
    pub f_number: Option<f64>,
    pub exposure: Option<String>,
    pub iso: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

/// 没有 EXIF 不算错误，返回空的 Meta
pub fn read(path: &Path) -> Result<Meta, String> {
    let file = File::open(path).map_err(|e| format!("无法打开：{e}"))?;
    // 不少相机和软件写出的 EXIF 不完全规范，保留能解析出来的部分
    let result = Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut BufReader::new(file))
        .or_else(|e| e.distill_partial_result(|_| {}));
    let exif = match result {
        Ok(x) => x,
        Err(exif::Error::NotFound(_)) => return Ok(Meta::default()),
        Err(e) => return Err(format!("EXIF 读取失败：{e}")),
    };
    let lng = coordinate(&exif, Tag::GPSLongitude, Tag::GPSLongitudeRef, "W", 180.0);
    let lat = coordinate(&exif, Tag::GPSLatitude, Tag::GPSLatitudeRef, "S", 90.0);
    let below_sea = uint(&exif, Tag::GPSAltitudeRef) == Some(1);
    Ok(Meta {
        taken: [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime]
            .into_iter()
            .find_map(|t| text(&exif, t).and_then(|s| parse_time(&s))),
        tz: text(&exif, Tag::OffsetTimeOriginal),
        make: text(&exif, Tag::Make),
        model: text(&exif, Tag::Model),
        lens: text(&exif, Tag::LensModel),
        position: lng.zip(lat).filter(|&(x, y)| x != 0.0 || y != 0.0),
        altitude: number(&exif, Tag::GPSAltitude).map(|v| if below_sea { -v } else { v }),
        direction: number(&exif, Tag::GPSImgDirection),
        focal: number(&exif, Tag::FocalLength),
        f_number: number(&exif, Tag::FNumber),
        exposure: exif.get_field(Tag::ExposureTime, In::PRIMARY).map(|f| f.display_value().to_string()),
        iso: uint(&exif, Tag::PhotographicSensitivity),
        width: uint(&exif, Tag::PixelXDimension).or_else(|| uint(&exif, Tag::ImageWidth)),
        height: uint(&exif, Tag::PixelYDimension).or_else(|| uint(&exif, Tag::ImageLength)),
    })
}

fn text(exif: &Exif, tag: Tag) -> Option<String> {
    let Value::Ascii(v) = &exif.get_field(tag, In::PRIMARY)?.value else { return None };
    let s = String::from_utf8_lossy(v.first()?).trim_matches(['\0', ' ']).to_string();
    Some(s).filter(|s| !s.is_empty())
}

fn uint(exif: &Exif, tag: Tag) -> Option<i32> {
    exif.get_field(tag, In::PRIMARY)?.value.get_uint(0).and_then(|v| i32::try_from(v).ok())
}

fn number(exif: &Exif, tag: Tag) -> Option<f64> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Rational(v) => v.first().map(|r| r.to_f64()),
        _ => None,
    }
    .filter(|v| v.is_finite())
}

// 度分秒 → 十进制度
fn coordinate(exif: &Exif, tag: Tag, ref_tag: Tag, negative: &str, max: f64) -> Option<f64> {
    let Value::Rational(v) = &exif.get_field(tag, In::PRIMARY)?.value else { return None };
    let degrees: f64 = v.iter().take(3).zip([1.0, 60.0, 3600.0]).map(|(r, d)| r.to_f64() / d).sum();
    let sign = if text(exif, ref_tag)?.eq_ignore_ascii_case(negative) { -1.0 } else { 1.0 };
    Some(sign * degrees).filter(|d| !v.is_empty() && d.is_finite() && d.abs() <= max)
}

// "YYYY:MM:DD HH:MM:SS"
fn parse_time(s: &str) -> Option<[u32; 6]> {
    let parts: Vec<u32> = s.split([':', ' ', '-', 'T']).map_while(|p| p.parse().ok()).collect();
    let t: [u32; 6] = parts.get(..6)?.try_into().ok()?;
    ((1..=9999).contains(&t[0]) && (1..=12).contains(&t[1]) && (1..=31).contains(&t[2])).then_some(t)
}
