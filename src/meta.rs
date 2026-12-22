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
    pub warning: Option<String>, // EXIF 不完全规范时的提示，写入报告
}

/// 没有 EXIF 不算错误，返回空的 Meta
pub fn read(path: &Path) -> Result<Meta, String> {
    let file = File::open(path).map_err(|e| format!("无法打开：{e}"))?;
    // 不少相机和软件写出的 EXIF 不完全规范，保留能解析出来的部分
    let mut warning = None;
    let result = Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut BufReader::new(file))
        .or_else(|e| {
            e.distill_partial_result(|errors| {
                let list: Vec<String> = errors.iter().map(ToString::to_string).collect();
                warning = Some(format!("EXIF 只读出一部分：{}", list.join("，")));
            })
        });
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
        warning,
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

// 标准规定是无符号分数，但有些手机写成有符号分数，两种都要接受
fn rationals(exif: &Exif, tag: Tag) -> Option<Vec<f64>> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Rational(v) => Some(v.iter().map(|r| r.to_f64()).collect()),
        Value::SRational(v) => Some(v.iter().map(|r| r.to_f64()).collect()),
        _ => None,
    }
}

fn number(exif: &Exif, tag: Tag) -> Option<f64> {
    rationals(exif, tag)?.first().copied().filter(|v| v.is_finite())
}

// 度分秒 → 十进制度
fn coordinate(exif: &Exif, tag: Tag, ref_tag: Tag, negative: &str, max: f64) -> Option<f64> {
    let v = rationals(exif, tag)?;
    let degrees: f64 = v.iter().take(3).zip([1.0, 60.0, 3600.0]).map(|(x, d)| x / d).sum();
    let degrees = if text(exif, ref_tag)?.eq_ignore_ascii_case(negative) { -degrees.abs() } else { degrees };
    Some(degrees).filter(|d| !v.is_empty() && d.is_finite() && d.abs() <= max)
}

// "YYYY:MM:DD HH:MM:SS"
fn parse_time(s: &str) -> Option<[u32; 6]> {
    let parts: Vec<u32> = s.split([':', ' ', '-', 'T']).map_while(|p| p.parse().ok()).collect();
    let t: [u32; 6] = parts.get(..6)?.try_into().ok()?;
    ((1..=9999).contains(&t[0]) && (1..=12).contains(&t[1]) && (1..=31).contains(&t[2])).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::{experimental::Writer, Field, Rational, SRational};

    fn position(value: fn(u32) -> Value) -> Option<(f64, f64)> {
        let field = |tag, value| Field { tag, ifd_num: In::PRIMARY, value };
        let fields = [
            field(Tag::GPSLatitudeRef, Value::Ascii(vec![b"N".to_vec()])),
            field(Tag::GPSLatitude, value(28)),
            field(Tag::GPSLongitudeRef, Value::Ascii(vec![b"E".to_vec()])),
            field(Tag::GPSLongitude, value(112)),
        ];
        let mut writer = Writer::new();
        fields.iter().for_each(|f| writer.push_field(f));
        let mut tiff = std::io::Cursor::new(Vec::new());
        writer.write(&mut tiff, false).unwrap();
        let path = std::env::temp_dir().join(format!("locus-gps-{}-{:p}.tif", std::process::id(), &tiff));
        std::fs::write(&path, tiff.into_inner()).unwrap();
        let meta = read(&path).unwrap();
        let _ = std::fs::remove_file(path);
        meta.position
    }

    #[test]
    fn reads_signed_and_unsigned_coordinates() {
        let unsigned = |d| Value::Rational([d, 0, 0].map(|n| Rational { num: n, denom: 1 }).to_vec());
        let signed = |d| Value::SRational([d as i32, 0, 0].map(|n| SRational { num: n, denom: 1 }).to_vec());
        assert_eq!(position(unsigned), Some((112.0, 28.0)));
        assert_eq!(position(signed), Some((112.0, 28.0)));
    }
}
