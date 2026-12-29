//! Original completion checks chunk boundaries and coded frame payloads.
//! Derivatives additionally require a decoded, static image without EXIF.
use image_webp::{WebPDecoder, vp8::Vp8Decoder};
use std::{fs::File, io::Cursor, os::unix::fs::FileExt};

pub(super) const CONFIRM_PIXELS: u64 = 24_000_000;
pub(super) const CONFIRM_BYTES: u32 = 32 * 1024 * 1024;

pub(super) fn token_offset(prefix: &[u8]) -> u32 {
    let tag = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], 0]);
    10 + (tag >> 5)
}

fn dimensions(tag: &[u8], len: u32, body: &[u8]) -> Option<(u32, u32)> {
    match tag {
        b"VP8L" if len > 5 && body[0] == 0x2f && body[4] >> 5 == 0 => {
            let packed = u32::from_le_bytes(body[1..5].try_into().ok()?);
            Some(((packed & 0x3fff) + 1, ((packed >> 14) & 0x3fff) + 1))
        }
        // Key frame, supported version (0..=3), show_frame, sync code.
        b"VP8 " if len > 10 && body[0] & 0x19 == 0x10 && body[3..6] == [0x9d, 1, 0x2a] => {
            let offset = token_offset(body);
            let w = u16::from_le_bytes(body[6..8].try_into().ok()?) & 0x3fff;
            let h = u16::from_le_bytes(body[8..10].try_into().ok()?) & 0x3fff;
            (w != 0 && h != 0 && offset > 10 && offset < len)
                .then_some((u32::from(w), u32::from(h)))
        }
        _ => None,
    }
}

pub(super) fn complete(file: &File, size: u64) -> bool {
    let mut budget = super::metadata::MAX_CHUNKS;
    chunks(file, 12, size, &mut budget, true, false).is_some()
}

// Only after a further unchanged sample. A decoder alone can accept
// zero-filled VP8 prefixes, so keep the initial quiet check conservative.
pub(super) fn confirm(file: &File, size: u64) -> bool {
    let mut budget = super::metadata::MAX_CHUNKS;
    chunks(file, 12, size, &mut budget, true, true).is_some()
}

// Seek past payloads, including metadata. ANMF permits only one level of
// nested frame chunks and shares the outer budget.
fn chunks(
    file: &File,
    start: u64,
    end: u64,
    budget: &mut usize,
    outer: bool,
    confirm: bool,
) -> Option<()> {
    let mut pos = start;
    let mut frame = false;
    let mut animation = false;
    let mut control = false;
    while pos < end {
        *budget = budget.checked_sub(1)?;
        let mut header = [0; 8];
        file.read_exact_at(&mut header, pos).ok()?;
        let len = u32::from_le_bytes(header[4..].try_into().ok()?);
        let body = pos + 8;
        let limit = body + u64::from(len);
        let next = limit + u64::from(len % 2);
        if next > end {
            return None;
        }
        match &header[..4] {
            b"VP8X" if outer && pos == start && len == 10 => {
                let mut flags = [0];
                file.read_exact_at(&mut flags, body).ok()?;
                animation = flags[0] & 2 != 0;
            }
            tag @ (b"VP8 " | b"VP8L") if !animation && !frame => {
                let mut prefix = [0; 10];
                file.read_exact_at(&mut prefix[..len.min(10) as usize], body)
                    .ok()?;
                let size = dimensions(tag, len, &prefix)?;
                // A preallocated file can have plausible dimensions before
                // any compressed data arrives (even a single VP8L signature).
                // Look for payload at the end of this frame, excluding RIFF
                // padding, headers and VP8's first partition. Encoders can
                // finish with zero bytes. Longer zero tails are ambiguous
                // so defer those originals until the confirmation pass.
                let (data, window) = if tag == b"VP8L" {
                    (5, 2)
                } else {
                    (token_offset(&prefix), 3)
                };
                let count = (len - data).min(window);
                let mut tail = [0; 3];
                file.read_exact_at(&mut tail[..count as usize], limit - u64::from(count))
                    .ok()?;
                let ambiguous = tail == [0; 3];
                if ambiguous && (!outer || !confirm) {
                    return None;
                }
                let small_lossless =
                    tag == b"VP8L" && len <= 64 * 1024 && size.0 <= 256 && size.1 <= 256;
                if outer && (ambiguous || small_lossless) {
                    if len > CONFIRM_BYTES || u64::from(size.0) * u64::from(size.1) > CONFIRM_PIXELS
                    {
                        return None;
                    }
                    // For small lossless frames even the final byte can
                    // distinguish a complete pixel from an unfinished one.
                    // Isolate the frame so metadata and canvas size cannot
                    // influence this check. Never decode animation frames.
                    let mut bytes = vec![0; 20 + (len + len % 2) as usize];
                    bytes[..12].copy_from_slice(b"RIFF\0\0\0\0WEBP");
                    bytes[4..8].copy_from_slice(&(12 + len + len % 2).to_le_bytes());
                    bytes[12..20].copy_from_slice(&header);
                    file.read_exact_at(&mut bytes[20..], body).ok()?;
                    // Preallocation alone cannot supply a compressed payload.
                    if bytes[20 + data as usize..20 + len as usize]
                        .iter()
                        .all(|b| *b == 0)
                        || decode(&bytes, size, false).is_none()
                    {
                        return None;
                    }
                }
                frame = true;
            }
            b"ANIM" if animation && !control && len == 6 => control = true,
            b"ANMF" if control && len > 16 => {
                chunks(file, body + 16, limit, budget, false, false)?;
                frame = true;
            }
            b"ANIM" | b"ANMF" | b"VP8X" | b"VP8 " | b"VP8L" => return None,
            b"ALPH" if !outer && !frame => (),
            _ if !outer || pos == start => return None,
            _ => (),
        }
        pos = next;
    }
    frame.then_some(())
}

#[cfg(test)]
thread_local! {
    pub(super) static CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Decoded {
    pub tint: Option<[u8; 3]>,
}

pub(super) fn validate(bytes: &[u8], expected: (u32, u32), sample: bool) -> Option<Decoded> {
    #[cfg(test)]
    CHECKS.set(CHECKS.get() + 1);
    if !matches!(
        expected,
        (1..=super::manifest::DETAIL, 1..=super::manifest::DETAIL)
    ) {
        return None;
    }
    decode(bytes, expected, sample)
}

fn decode(bytes: &[u8], expected: (u32, u32), sample: bool) -> Option<Decoded> {
    if frame(bytes, false) != Some(expected) {
        return None;
    }
    let mut decoder = WebPDecoder::new(Cursor::new(bytes)).ok()?;
    if decoder.is_animated() || decoder.dimensions() != expected {
        return None;
    }
    // A single lossy chunk needs the same complete VP8 decode but no
    // upsampling or RGB output buffer. Extended images may also carry alpha.
    if !sample && &bytes[12..16] == b"VP8 " {
        let len = u32::from_le_bytes(bytes[16..20].try_into().expect("checked chunk")) as usize;
        if bytes.len() - 20 == len + len % 2 {
            let frame = Vp8Decoder::decode_frame(&bytes[20..20 + len]).ok()?;
            return (frame.keyframe
                && frame.for_display
                && (u32::from(frame.width), u32::from(frame.height)) == expected)
                .then_some(Decoded { tint: None });
        }
    }
    let mut pixels = vec![0; decoder.output_buffer_size()?];
    decoder.read_image(&mut pixels).ok()?;
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    Some(Decoded {
        tint: if sample {
            tint(&pixels, expected, channels)
        } else {
            None
        },
    })
}

// Sample cell centres on at most a 32 × 32 grid. Ignore hidden colour in
// transparent pixels and reject nearly neutral averages (including codec noise).
fn tint(pixels: &[u8], (width, height): (u32, u32), channels: usize) -> Option<[u8; 3]> {
    let centres = |n: u32| {
        let cells = n.min(32);
        (0..cells).map(move |i| (2 * i + 1) * n / (2 * cells))
    };
    let mut sum = [0_u32; 3];
    let mut count = 0;
    for y in centres(height) {
        for x in centres(width) {
            let offset = (y * width + x) as usize * channels;
            let pixel = pixels.get(offset..offset + channels)?;
            if channels == 4 && pixel[3] < 224 {
                continue;
            }
            for (total, &value) in sum.iter_mut().zip(pixel) {
                *total += u32::from(value);
            }
            count += 1;
        }
    }
    let [r, g, b] = sum;
    let low = r.min(g).min(b);
    let spread = r.max(g).max(b) - low;
    if count == 0 || spread < 12 * count {
        return None;
    }
    Some(sum.map(|v| u8::try_from((v - low) * 255 / spread).expect("normalised channel")))
}

#[cfg(test)]
#[test]
fn tint_ignores_transparency_noise_and_balanced_colour() {
    assert_eq!(tint(&[255, 0, 0, 0], (1, 1), 4), None);
    assert_eq!(tint(&[98, 104, 100], (1, 1), 3), None);
    assert_eq!(tint(&[255, 0, 0, 0, 255, 255], (2, 1), 3), None);
    assert_eq!(
        tint(&[255, 0, 0, 0, 40, 120, 200, 255], (1, 2), 4),
        Some([0, 127, 255])
    );
}

// Before decoding a static image, check the coded frame dimensions separately
// from the canvas. Staged originals may contain EXIF, derivatives never may.
pub(super) fn frame(data: &[u8], allow_exif: bool) -> Option<(u32, u32)> {
    Some(still(data, allow_exif)?.size)
}

pub(super) struct Still<'a> {
    pub size: (u32, u32),
    pub vp8: Option<&'a [u8]>,
}

pub(super) fn still(mut data: &[u8], allow_exif: bool) -> Option<Still<'_>> {
    let forbidden_flags = if allow_exif { 2 } else { 0x0a };
    let header = data.split_off(..12)?;
    let riff = u32::from_le_bytes(header[4..8].try_into().ok()?);
    if &header[..4] != b"RIFF"
        || &header[8..] != b"WEBP"
        || u64::from(riff) != data.len() as u64 + 4
    {
        return None;
    }
    let mut frame = None;
    for index in 0..super::metadata::MAX_CHUNKS {
        if data.is_empty() {
            return frame;
        }
        let tag = data.split_off(..4)?;
        let len = u32::from_le_bytes(data.split_off(..4)?.try_into().ok()?);
        let body = data.split_off(..usize::try_from(len).ok()?)?;
        if len % 2 != 0 {
            data.split_off_first()?;
        }
        match tag {
            b"VP8X" if index == 0 && len == 10 && body[0] & forbidden_flags == 0 => (),
            b"VP8 " | b"VP8L" if frame.is_none() => {
                frame = Some(Still {
                    size: dimensions(tag, len, body)?,
                    vp8: (tag == b"VP8 ").then_some(body),
                });
            }
            b"EXIF" | b"eXIf" if !allow_exif => return None,
            b"VP8X" | b"VP8 " | b"VP8L" | b"ANIM" | b"ANMF" => return None,
            _ if index == 0 => return None,
            _ => (),
        }
    }
    if data.is_empty() { frame } else { None }
}
