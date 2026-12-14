//! Header-only dimensions. JPEG's full image decoder buffers the entire input,
//! so seek over unrelated segments and pass just TIFF data to image.
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
};

use image::metadata::Orientation;
use imagesize::ImageType;

pub(super) fn dimensions(file: &File) -> Option<(u32, u32, u8)> {
    let mut reader = BufReader::new(file);
    let kind = imagesize::reader_type(&mut reader).ok()?;
    let size = kind.reader_size(&mut reader).ok()?;
    let mut w = u32::try_from(size.width).ok()?;
    let mut h = u32::try_from(size.height).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let orientation = exif(&mut reader, kind)
        .ok()
        .flatten()
        .map_or(1, Orientation::to_exif);
    if orientation >= 5 {
        std::mem::swap(&mut w, &mut h);
    }
    Some((w, h, orientation))
}

fn exif(reader: &mut (impl Read + Seek), kind: ImageType) -> io::Result<Option<Orientation>> {
    let start = match kind {
        ImageType::Jpeg => 2,
        ImageType::Png => 8,
        ImageType::Webp => 12,
        // imagesize already honours the AVIF container's irot.
        _ => return Ok(None),
    };
    reader.seek(SeekFrom::Start(start))?;
    loop {
        let (is_exif, len, padding) = match kind {
            ImageType::Jpeg => {
                let mut marker = [0; 2];
                reader.read_exact(&mut marker)?;
                if marker[0] != 0xff || matches!(marker[1], 0xda | 0xd9) {
                    return Ok(None);
                }
                let mut size = [0; 2];
                reader.read_exact(&mut size)?;
                let Some(len) = u16::from_be_bytes(size).checked_sub(2) else {
                    return Ok(None);
                };
                (marker[1] == 0xe1, u32::from(len), 0)
            }
            ImageType::Png => {
                let (mut size, mut tag) = ([0; 4], [0; 4]);
                reader.read_exact(&mut size)?;
                reader.read_exact(&mut tag)?;
                if &tag == b"IEND" {
                    return Ok(None);
                }
                (&tag == b"eXIf", u32::from_be_bytes(size), 4)
            }
            ImageType::Webp => {
                let (mut tag, mut size) = ([0; 4], [0; 4]);
                reader.read_exact(&mut tag)?;
                reader.read_exact(&mut size)?;
                let len = u32::from_le_bytes(size);
                (&tag == b"EXIF", len, len % 2)
            }
            _ => return Ok(None),
        };
        // Bound allocations even for a bogus 32-bit PNG or RIFF chunk length.
        if is_exif && len <= 4 * 1024 * 1024 {
            let mut chunk = vec![0; len as usize];
            reader.read_exact(&mut chunk)?;
            let data = chunk.strip_prefix(b"Exif\0\0").unwrap_or(&chunk);
            if let Some(value) = Orientation::from_exif_chunk(data) {
                return Ok(Some(value));
            }
            reader.seek_relative(i64::from(padding))?;
        } else {
            reader.seek_relative(i64::from(len) + i64::from(padding))?;
        }
    }
}
