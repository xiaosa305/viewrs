const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

pub fn encode(ico: &[u8]) -> Result<Vec<u8>, &'static str> {
    let Some([0, 0, 1, 0, lo, hi, ..]) = ico.get(..6) else {
        return Err("invalid ICO header");
    };
    let count = u16::from_le_bytes([*lo, *hi]);
    if count == 0 {
        return Err("empty ICO directory");
    }
    let data_start = 6 + usize::from(count) * 16;
    let directory = ico.get(6..data_start).ok_or("truncated ICO directory")?;
    let mut group = ico[..6].to_vec();
    let mut res = Vec::new();
    resource(&mut res, 0, 0, 0, &[]);
    let mut remaining = ico.len() - data_start;
    for (id, entry) in (1..=count).zip(directory.as_chunks::<16>().0) {
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        if entry[3] != 0 || offset < data_start || size == 0 || size > remaining {
            return Err("invalid ICO entry");
        }
        let image = ico
            .get(offset..)
            .and_then(|data| data.get(..size))
            .ok_or("truncated ICO image")?;
        validate_image(image, entry[0], entry[1])?;
        remaining -= size;
        resource(&mut res, RT_ICON, id, 0x1010, image);
        // GRPICONDIRENTRY replaces the file offset with a WORD resource ID.
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    Ok(res)
}

fn validate_image(image: &[u8], width: u8, height: u8) -> Result<(), &'static str> {
    let edge = |n| if n == 0 { 256 } else { u32::from(n) };
    let (w, h) = (edge(width), edge(height));
    if image.starts_with(b"\x89PNG\r\n\x1a\n") {
        if image.len() < 45
            || image[8..16] != *b"\0\0\0\rIHDR"
            || image[16..20] != w.to_be_bytes()
            || image[20..24] != h.to_be_bytes()
            || !image.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
        {
            return Err("invalid ICO PNG");
        }
    } else {
        // The DIB height includes both the color bitmap and the AND mask.
        if image.len() < 40
            || image[4..8] != w.to_le_bytes()
            || image[8..12] != (2 * h).to_le_bytes()
            || image[12..14] != 1u16.to_le_bytes()
        {
            return Err("invalid ICO bitmap");
        }
        let header = u32::from_le_bytes([image[0], image[1], image[2], image[3]]);
        let depth = u16::from_le_bytes([image[14], image[15]]);
        if !matches!(header, 40 | 52 | 56 | 108 | 124) || !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32)
        {
            return Err("unsupported ICO bitmap header");
        }
        let stride = |bits: u32| (w * bits).div_ceil(32) * 4;
        if image.len() < (header + h * (stride(u32::from(depth)) + stride(1))) as usize {
            return Err("truncated ICO bitmap");
        }
    }
    Ok(())
}

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    // Ordinal type and name yield a fixed 32-byte, DWORD-aligned RESOURCEHEADER.
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for word in [0xffff, kind, 0xffff, id, 0, 0, flags, 0, 0, 0, 0, 0] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dib_icon() -> Vec<u8> {
        let mut ico = vec![
            0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0, 48, 0, 0, 0, 22, 0, 0, 0, 40, 0, 0, 0, 1, 0,
            0, 0, 2, 0, 0, 0, 1, 0, 32, 0,
        ];
        ico.resize(22 + 40, 0);
        ico.extend_from_slice(&[5, 10, 20, 255, 0, 0, 0, 0]);
        ico
    }

    #[test]
    fn null_header_and_dib_bytes_are_preserved() {
        let ico = dib_icon();
        let res = encode(&ico).unwrap();
        assert_eq!(
            &res[..32],
            &[
                0, 0, 0, 0, 32, 0, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0
            ]
        );
        assert_eq!(&res[64..112], &ico[22..]);
        assert_eq!(res[112..116], 20u32.to_le_bytes());
        assert_eq!(res.len(), 112 + 32 + 6 + 14);
        assert_eq!(&res[144..162], &ico[..18]);
        assert_eq!(res[162..], [1, 0]);
    }

    #[test]
    fn rejects_truncation_bad_headers_and_out_of_bounds_entries() {
        let ico = dib_icon();
        for len in 0..ico.len() {
            assert!(encode(&ico[..len]).is_err());
        }
        for (index, value) in [
            (0, 1),
            (2, 2),
            (4, 0),
            (4, 2),
            (9, 1),
            (14, 0),
            (14, 47),
            (18, 21),
            (22, 0),
            (26, 0),
        ] {
            let mut invalid = ico.clone();
            invalid[index] = value;
            assert!(encode(&invalid).is_err());
        }
        for offset in [14, 18] {
            let mut invalid = ico.clone();
            invalid[offset..offset + 4].fill(255);
            assert!(encode(&invalid).is_err());
        }
    }
}
