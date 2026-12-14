//! Validate one static WebP derivative. Checking VP8X alone only verifies
//! the canvas. Bound both the decoder input and the actual coded frame.
use image::{ImageDecoder, codecs::webp::WebPDecoder};
use std::io::Cursor;

pub(super) fn valid(bytes: &[u8], expected: (u32, u32)) -> bool {
    if !matches!(expected, (1..=2400, 1..=2400)) || frame(bytes) != Some(expected) {
        return false;
    }
    let Ok(decoder) = WebPDecoder::new(Cursor::new(bytes)) else {
        return false;
    };
    if decoder.has_animation() || decoder.dimensions() != expected {
        return false;
    }
    let Ok(length) = usize::try_from(decoder.total_bytes()) else {
        return false;
    };
    decoder.read_image(&mut vec![0; length]).is_ok()
}

fn frame(mut data: &[u8]) -> Option<(u32, u32)> {
    let header = data.split_off(..12)?;
    let riff = u32::from_le_bytes(header[4..8].try_into().ok()?);
    if &header[..4] != b"RIFF"
        || &header[8..] != b"WEBP"
        || u64::from(riff) != data.len() as u64 + 4
    {
        return None;
    }
    let mut size = None;
    for index in 0..super::metadata::MAX_CHUNKS {
        if data.is_empty() {
            return size;
        }
        let tag = data.split_off(..4)?;
        let len = u32::from_le_bytes(data.split_off(..4)?.try_into().ok()?);
        let body = data.split_off(..usize::try_from(len).ok()?)?;
        if len % 2 != 0 {
            data.split_off_first()?;
        }
        match tag {
            b"VP8X" if index == 0 && len == 10 && body[0] & 0x0a == 0 => (),
            b"VP8 " if size.is_none() && len > 10 => {
                let width = u16::from_le_bytes(body[6..8].try_into().ok()?) & 0x3fff;
                let height = u16::from_le_bytes(body[8..10].try_into().ok()?) & 0x3fff;
                size = Some((u32::from(width), u32::from(height)));
            }
            b"VP8L" if size.is_none() && len > 5 => {
                let packed = u32::from_le_bytes(body[1..5].try_into().ok()?);
                size = Some(((packed & 0x3fff) + 1, ((packed >> 14) & 0x3fff) + 1));
            }
            b"EXIF" | b"eXIf" | b"VP8X" | b"VP8 " | b"VP8L" | b"ANIM" | b"ANMF" => return None,
            _ if index == 0 => return None,
            _ => (),
        }
    }
    if data.is_empty() { size } else { None }
}
