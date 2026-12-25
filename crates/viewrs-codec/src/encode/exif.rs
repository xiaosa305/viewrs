use std::collections::BTreeMap;

use image::metadata::Orientation;
use viewrs_core::CancelToken;

use super::{
    EncodeError, ExifPolicy, ExifWriteStatus, ExportFormat, ExportOptions, check_cancelled,
};

pub(super) fn prepare(
    options: &ExportOptions,
    cancel: &CancelToken,
) -> Result<(ExifWriteStatus, Option<Vec<u8>>), EncodeError> {
    use ExifWriteStatus::*;
    if options.exif_policy == ExifPolicy::Strip {
        return Ok((Stripped, None));
    }
    let Some(raw) = options.raw_exif.as_deref() else {
        return Ok((NoSourceExif, None));
    };
    let limit = match options.format {
        // APP1 的两字节长度包含自身及六字节 Exif 头。
        ExportFormat::Jpeg { .. } => u16::MAX as usize - 8,
        ExportFormat::Png | ExportFormat::WebPLossless => i32::MAX as usize,
        _ => return Ok((SkippedUnsupportedFormat, None)),
    };
    if raw.len() > limit {
        return Ok((FallbackStrippedTooLarge, None));
    }
    let Some(has_orientation) = validate(raw, cancel) else {
        check_cancelled(cancel)?;
        return Ok((FallbackStrippedMalformed, None));
    };
    let mut data = Vec::new();
    data.try_reserve_exact(raw.len())
        .map_err(|_| EncodeError::AllocationFailed)?;
    for chunk in raw.chunks(64 * 1024) {
        check_cancelled(cancel)?;
        data.extend_from_slice(chunk);
    }
    if has_orientation && Orientation::remove_from_exif_chunk(&mut data).is_none() {
        return Ok((FallbackStrippedMalformed, None));
    }
    Ok((PreservedNormalized, Some(data)))
}

// 区分有效但没有方向的 EXIF 和损坏的目录。仅 IFD0 的方向影响主图，缩略图方向原样保留。
fn validate(raw: &[u8], cancel: &CancelToken) -> Option<bool> {
    let little = match raw.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |data: &[u8]| -> Option<u16> {
        let bytes = data.first_chunk::<2>()?;
        Some(if little {
            u16::from_le_bytes(*bytes)
        } else {
            u16::from_be_bytes(*bytes)
        })
    };
    let long = |data: &[u8]| -> Option<usize> {
        let bytes = data.first_chunk::<4>()?;
        Some(if little {
            u32::from_le_bytes(*bytes)
        } else {
            u32::from_be_bytes(*bytes)
        } as usize)
    };
    let first = long(&raw[4..])?;
    let mut pending = vec![first];
    let mut directories = BTreeMap::new();
    let mut orientation = false;
    while let Some(offset) = pending.pop() {
        if cancel.is_cancelled() || offset < 8 || !offset.is_multiple_of(2) {
            return None;
        }
        let directory = raw.get(offset..)?;
        let count = usize::from(short(directory)?);
        let table_end = 2 + count * 12;
        let entries = directory.get(2..table_end)?;
        let next = long(&directory[table_end..])?;
        let end = offset + table_end + 4;
        // 拒绝循环或互相覆盖的目录，避免畸形指针导致重复遍历。
        if directories
            .range(..end)
            .next_back()
            .is_some_and(|(_, &previous_end)| previous_end > offset)
        {
            return None;
        }
        directories.insert(offset, end);
        if next != 0 {
            pending.push(next);
        }
        for entry in entries.as_chunks::<12>().0 {
            if matches!(short(entry)?, 0x8769 | 0x8825 | 0xa005) {
                if short(&entry[2..])? != 4 || long(&entry[4..])? != 1 {
                    return None;
                }
                pending.push(long(&entry[8..])?);
            }
        }
    }
    // 先收集全部目录，再检查外置数据，避免漏掉后续目录或为每个字段保存区间。
    for (&offset, &end) in &directories {
        if cancel.is_cancelled() {
            return None;
        }
        for entry in raw[offset + 2..end - 4].as_chunks::<12>().0 {
            let tag = short(entry)?;
            let kind = short(&entry[2..])?;
            let count = long(&entry[4..])?;
            let size = match kind {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => return None,
            };
            let length = count.checked_mul(size)?;
            if length == 0 {
                return None;
            }
            if length > 4 {
                let start = long(&entry[8..])?;
                let data_end = start.checked_add(length)?;
                if start < 8
                    || data_end > raw.len()
                    || directories
                        .range(..data_end)
                        .next_back()
                        .is_some_and(|(_, &directory_end)| directory_end > start)
                {
                    return None;
                }
            }
            if tag == 0x0112 && offset == first {
                if orientation || kind != 3 || count != 1 || !(1..=8).contains(&short(&entry[8..])?)
                {
                    return None;
                }
                orientation = true;
            }
        }
    }
    Some(orientation)
}
