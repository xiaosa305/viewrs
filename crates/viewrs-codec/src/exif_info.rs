use std::{error::Error, fmt};

use exif::{Exif, In, Rational, Reader, Tag, Value};

use crate::ExifOrientation;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExifEntry {
    pub tag: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExifSummary {
    pub make: Option<String>,
    pub model: Option<String>,
    pub date_time: Option<String>,
    /// 曝光时间，单位为秒。
    pub exposure_time: Option<f64>,
    pub f_number: Option<f64>,
    pub iso: Option<u32>,
    /// 实际焦距，单位为毫米。
    pub focal_length: Option<f64>,
    pub lens_model: Option<String>,
    pub orientation: Option<ExifOrientation>,
    /// 十进制度数，依次为纬度和经度，南纬和西经为负。
    pub gps: Option<(f64, f64)>,
    /// 按解析顺序保留各目录的全部字段，包括重复标签。
    pub entries: Vec<ExifEntry>,
}

#[derive(Debug)]
pub enum ExifParseError {
    Empty,
    Malformed(exif::Error),
}

impl fmt::Display for ExifParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty EXIF data"),
            Self::Malformed(error) => write!(f, "invalid EXIF data: {error}"),
        }
    }
}

impl Error for ExifParseError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Empty => None,
            Self::Malformed(error) => Some(error),
        }
    }
}

/// 解析 [`crate::DecodedImage::raw_exif`] 返回的 TIFF 数据。常用字段只取主图目录。
pub fn parse_exif_summary(raw_exif: &[u8]) -> Result<ExifSummary, ExifParseError> {
    if raw_exif.is_empty() {
        return Err(ExifParseError::Empty);
    }
    let exif = Reader::new()
        .read_raw(raw_exif.to_vec())
        .map_err(ExifParseError::Malformed)?;
    if exif.fields().len() == 0 {
        return Err(ExifParseError::Empty);
    }
    let text = |tag| ascii(&exif, tag).map(str::to_owned);
    let uint = |tag| exif.get_field(tag, In::PRIMARY)?.value.get_uint(0);
    let rational = |tag| {
        let Value::Rational(values) = &exif.get_field(tag, In::PRIMARY)?.value else {
            return None;
        };
        let [value] = values.as_slice() else {
            return None;
        };
        decimal(value)
    };
    let orientation = uint(Tag::Orientation)
        .and_then(|value| u16::try_from(value).ok())
        .and_then(ExifOrientation::from_exif_value);

    let entries = exif
        .fields()
        .map(|field| ExifEntry {
            tag: field.tag.to_string(),
            value: field.display_value().with_unit(&exif).to_string(),
        })
        .collect();
    Ok(ExifSummary {
        make: text(Tag::Make),
        model: text(Tag::Model),
        date_time: text(Tag::DateTimeOriginal).or_else(|| text(Tag::DateTime)),
        exposure_time: rational(Tag::ExposureTime),
        f_number: rational(Tag::FNumber),
        iso: uint(Tag::ISOSpeed).or_else(|| uint(Tag::PhotographicSensitivity)),
        focal_length: rational(Tag::FocalLength),
        lens_model: text(Tag::LensModel),
        orientation,
        gps: coordinate(&exif, Tag::GPSLatitude, Tag::GPSLatitudeRef).zip(coordinate(
            &exif,
            Tag::GPSLongitude,
            Tag::GPSLongitudeRef,
        )),
        entries,
    })
}

fn ascii(exif: &Exif, tag: Tag) -> Option<&str> {
    let Value::Ascii(values) = &exif.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let text = std::str::from_utf8(values.first()?).ok()?.trim();
    (!text.is_empty()).then_some(text)
}

fn decimal(value: &Rational) -> Option<f64> {
    (value.denom != 0).then(|| value.to_f64())
}

fn coordinate(exif: &Exif, tag: Tag, reference: Tag) -> Option<f64> {
    let (limit, sign) = match (reference, ascii(exif, reference)?) {
        (Tag::GPSLatitudeRef, "N") => (90.0, 1.0),
        (Tag::GPSLatitudeRef, "S") => (90.0, -1.0),
        (Tag::GPSLongitudeRef, "E") => (180.0, 1.0),
        (Tag::GPSLongitudeRef, "W") => (180.0, -1.0),
        _ => return None,
    };
    let Value::Rational(values) = &exif.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let [degrees, minutes, seconds] = values.as_slice() else {
        return None;
    };
    let minutes = decimal(minutes)?;
    let seconds = decimal(seconds)?;
    if minutes >= 60.0 || seconds >= 60.0 {
        return None;
    }
    let angle = decimal(degrees)? + minutes / 60.0 + seconds / 3600.0;
    (angle <= limit).then_some(sign * angle)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use crate::{CancelToken, DecodeLimits, decode_bytes};
    use exif::{Field, experimental::Writer};
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    use super::*;

    fn field(tag: Tag, value: Value) -> Field {
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        }
    }

    fn string(tag: Tag, text: &str) -> Field {
        field(tag, Value::Ascii(vec![text.as_bytes().to_vec()]))
    }

    fn write(fields: &[Field]) -> Vec<u8> {
        let mut writer = Writer::new();
        for f in fields {
            writer.push_field(f);
        }
        let mut bytes = Cursor::new(Vec::new());
        writer.write(&mut bytes, true).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn reads_primary_fields_from_decoded_image_and_preserves_directory_order() {
        let bytes = write(&[
            string(Tag::Make, "Viewrs"),
            string(Tag::Model, "Camera"),
            field(Tag::Orientation, Value::Short(vec![6])),
            string(Tag::DateTime, "2026:07:04 11:12:13"),
            string(Tag::DateTimeOriginal, "2025:01:02 03:04:05"),
            field(Tag::PhotographicSensitivity, Value::Short(vec![400])),
            field(Tag::ExposureTime, Value::Rational(vec![(1, 125).into()])),
            field(Tag::FNumber, Value::Rational(vec![(28, 10).into()])),
            field(Tag::FocalLength, Value::Rational(vec![(50, 1).into()])),
            string(Tag::LensModel, "Prime"),
            Field {
                ifd_num: In::THUMBNAIL,
                ..string(Tag::Make, "Thumbnail")
            },
        ]);
        let mut png = Vec::new();
        let mut encoder = PngEncoder::new(&mut png);
        encoder.set_exif_metadata(bytes).unwrap();
        encoder
            .write_image(&[0, 0, 0], 1, 1, ExtendedColorType::Rgb8)
            .unwrap();
        let image =
            decode_bytes(&png, None, &DecodeLimits::default(), &CancelToken::new()).unwrap();
        let summary = parse_exif_summary(image.raw_exif().unwrap()).unwrap();
        assert_eq!(summary.make.as_deref(), Some("Viewrs"));
        assert_eq!(summary.model.as_deref(), Some("Camera"));
        assert_eq!(summary.date_time.as_deref(), Some("2025:01:02 03:04:05"));
        assert_eq!(summary.exposure_time, Some(1.0 / 125.0));
        assert_eq!(summary.f_number, Some(2.8));
        assert_eq!(summary.focal_length, Some(50.0));
        assert_eq!(summary.iso, Some(400));
        assert_eq!(summary.lens_model.as_deref(), Some("Prime"));
        assert_eq!(summary.orientation, Some(ExifOrientation::Rotate90));
        assert_eq!(
            summary
                .entries
                .iter()
                .map(|e| e.tag.as_str())
                .collect::<Vec<_>>(),
            [
                "Make",
                "Model",
                "Orientation",
                "DateTime",
                "ExposureTime",
                "FNumber",
                "PhotographicSensitivity",
                "DateTimeOriginal",
                "FocalLength",
                "LensModel",
                "Make"
            ]
        );
        assert!(summary.entries.last().unwrap().value.contains("Thumbnail"));
    }

    #[test]
    fn checks_gps_directions_ranges_and_denominators() {
        let gps = |latitude, longitude, degrees, minutes, denom| {
            let bytes = write(&[
                string(Tag::GPSLatitudeRef, latitude),
                field(
                    Tag::GPSLatitude,
                    Value::Rational(vec![
                        (degrees, 1).into(),
                        (minutes, 1).into(),
                        (0, denom).into(),
                    ]),
                ),
                string(Tag::GPSLongitudeRef, longitude),
                field(
                    Tag::GPSLongitude,
                    Value::Rational(vec![(75, 1).into(), (15, 1).into(), (18, 1).into()]),
                ),
            ]);
            parse_exif_summary(&bytes).unwrap().gps
        };
        assert_eq!(gps("S", "W", 12, 30, 1), Some((-12.5, -75.255)));
        assert_eq!(gps("N", "E", 12, 30, 1), Some((12.5, 75.255)));
        assert_eq!(gps("E", "W", 12, 30, 1), None);
        assert_eq!(gps("N", "E", 12, 30, 0), None);
        assert_eq!(gps("N", "E", 90, 1, 1), None);
        assert_eq!(gps("N", "E", 12, 60, 1), None);
    }

    #[test]
    fn retains_valid_fields_when_optional_values_are_invalid() {
        let bytes = write(&[
            string(Tag::DateTime, "2020:01:01 00:00:00"),
            field(Tag::Orientation, Value::Long(vec![65542])),
            field(Tag::ExposureTime, Value::Rational(vec![(1, 0).into()])),
        ]);
        let summary = parse_exif_summary(&bytes).unwrap();
        assert_eq!(summary.date_time.as_deref(), Some("2020:01:01 00:00:00"));
        assert_eq!(summary.orientation, None);
        assert_eq!(summary.exposure_time, None);
        assert_eq!(summary.entries.len(), 3);
    }

    #[test]
    fn rejects_empty_corrupt_and_truncated_tiff() {
        assert!(matches!(
            parse_exif_summary(&[]),
            Err(ExifParseError::Empty)
        ));
        for data in [
            &b"garbage!"[..],
            b"II*\0\xff\xff\xff\xff",
            b"MM\0*\0\0\0\x08\0\0\0\0\0\x08",
        ] {
            assert!(matches!(
                parse_exif_summary(data),
                Err(ExifParseError::Malformed(_))
            ));
        }
        let bytes = write(&[string(Tag::Make, "Viewrs")]);
        assert!(parse_exif_summary(&bytes[..bytes.len() - 2]).is_err());
    }
}
