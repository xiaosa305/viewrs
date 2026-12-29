// Little-endian, uncompressed 16-bit linear DNG with a black-to-white ramp.
pub(super) fn dng() -> Vec<u8> {
    let width = 16u32;
    let height = 8u32;
    let length = width * height * 2;
    let count = 12u16;
    let offset = 8 + 2 + u32::from(count) * 12 + 4;
    let mut data = b"II*\0\x08\0\0\0".to_vec();
    data.extend(count.to_le_bytes());
    for (tag, kind, n, value) in [
        (256u16, 4u16, 1u32, width),
        (257, 4, 1, height),
        (258, 3, 1, 16),
        (259, 3, 1, 1),
        (262, 3, 1, 34892),
        (273, 4, 1, offset),
        (274, 3, 1, 6),
        (277, 3, 1, 1),
        (278, 4, 1, height),
        (279, 4, 1, length),
        (50706, 1, 4, 0x0401),
        (50708, 2, 4, u32::from_le_bytes(*b"P4A\0")),
    ] {
        data.extend(tag.to_le_bytes());
        data.extend(kind.to_le_bytes());
        data.extend(n.to_le_bytes());
        data.extend(value.to_le_bytes());
    }
    data.extend([0; 4]);
    for i in 0..width * height {
        let sample = ((i % width) * 65535 / (width - 1)) as u16;
        data.extend(sample.to_le_bytes());
    }
    data
}
