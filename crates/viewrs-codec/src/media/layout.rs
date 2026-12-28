use crate::{CancelToken, DecodeError, DecodeLimits, LoopCount, cancel::check_cancelled};

fn invalid() -> DecodeError {
    DecodeError::DecodeFailed("invalid animation blocks".into())
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8], DecodeError> {
    let (part, rest) = data.split_at_checked(len).ok_or_else(invalid)?;
    *data = rest;
    Ok(part)
}

fn palette(data: &mut &[u8], flags: u8) -> Result<(), DecodeError> {
    if flags & 0x80 != 0 {
        take(data, 6 << (flags & 7))?;
    }
    Ok(())
}

// The image GIF iterator doesn't distinguish an absent repeat extension from infinite playback.
// Walk length-delimited blocks so palette, comment and compressed bytes cannot fake a loop tag.
pub(super) fn gif(
    mut data: &[u8],
    first_only: bool,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<(usize, LoopCount), DecodeError> {
    let header = take(&mut data, 13)?;
    palette(&mut data, header[10])?;
    let mut frames = 0;
    let mut plays = LoopCount::Finite(1);
    loop {
        check_cancelled(cancel)?;
        match take(&mut data, 1)?[0] {
            0x3b => return Ok((frames, plays)),
            0x21 => {
                let extension = take(&mut data, 1)?[0];
                if extension == 0xff {
                    let size = take(&mut data, 1)?[0];
                    let name = take(&mut data, size.into())?;
                    if matches!(name, b"NETSCAPE2.0" | b"ANIMEXTS1.0")
                        && let [3, 1, lo, hi, ..] = data
                    {
                        plays = match u16::from_le_bytes([*lo, *hi]) {
                            0 => LoopCount::Infinite,
                            repeat => LoopCount::Finite(u32::from(repeat) + 1),
                        };
                    }
                }
            }
            0x2c => {
                frames += 1;
                if frames > limits.max_animation_frames {
                    return Err(DecodeError::LimitExceeded);
                }
                let descriptor = take(&mut data, 9)?;
                let width = u16::from_le_bytes([descriptor[4], descriptor[5]]);
                let height = u16::from_le_bytes([descriptor[6], descriptor[7]]);
                if u32::from(width) > limits.max_width
                    || u32::from(height) > limits.max_height
                    || u64::from(width) * u64::from(height) > limits.max_alloc_bytes / 4
                {
                    return Err(DecodeError::LimitExceeded);
                }
                if first_only {
                    return Ok((1, plays));
                }
                palette(&mut data, descriptor[8])?;
                take(&mut data, 1)?; // LZW minimum code size
            }
            _ => return Err(invalid()),
        }
        loop {
            check_cancelled(cancel)?;
            let len = take(&mut data, 1)?[0];
            if len == 0 {
                break;
            }
            take(&mut data, len.into())?;
        }
    }
}

pub(super) fn apng(mut data: &[u8], cancel: &CancelToken) -> Result<usize, DecodeError> {
    take(&mut data, 8)?;
    loop {
        check_cancelled(cancel)?;
        let len =
            u32::from_be_bytes(take(&mut data, 4)?.try_into().map_err(|_| invalid())?) as usize;
        let name = take(&mut data, 4)?;
        let payload = take(&mut data, len)?;
        if name == b"acTL" {
            let [a, b, c, d, ..] = payload else {
                return Err(invalid());
            };
            return Ok(u32::from_be_bytes([*a, *b, *c, *d]) as usize);
        }
        take(&mut data, 4)?; // CRC
    }
}

pub(super) fn webp(mut data: &[u8], cancel: &CancelToken) -> Result<usize, DecodeError> {
    let header = take(&mut data, 12)?;
    let len = u32::from_le_bytes(header[4..8].try_into().map_err(|_| invalid())?) as usize;
    let mut chunks = take(&mut data, len.checked_sub(4).ok_or_else(invalid)?)?;
    let mut count = 0;
    while !chunks.is_empty() {
        check_cancelled(cancel)?;
        let name = take(&mut chunks, 4)?;
        let len =
            u32::from_le_bytes(take(&mut chunks, 4)?.try_into().map_err(|_| invalid())?) as usize;
        take(&mut chunks, len)?;
        take(&mut chunks, len % 2)?;
        if name == b"ANMF" {
            count += 1;
        }
    }
    Ok(count)
}
