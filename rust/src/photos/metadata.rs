//! Header-only dimensions. JPEG's full image decoder buffers the entire input,
//! so read only the markers before the first scan and pass TIFF data to image.
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
};

use image::metadata::Orientation;
use imagesize::ImageType;

const HEADER_LIMIT: u64 = 4 * 1024 * 1024;

pub(super) fn dimensions(file: &File) -> Option<(u32, u32, u8)> {
    let mut reader = BufReader::new(file);
    let kind = imagesize::reader_type(&mut reader).ok()?;
    let (mut w, mut h, orientation) = if kind == ImageType::Jpeg {
        reader.seek(SeekFrom::Start(2)).ok()?;
        jpeg(reader.take(HEADER_LIMIT)).ok()?
    } else {
        let size = kind.reader_size(&mut reader).ok()?;
        let orientation = exif_chunk(&mut reader, kind)
            .ok()
            .flatten()
            .filter(|&len| u64::from(len) <= HEADER_LIMIT)
            .and_then(|len| {
                let mut chunk = vec![0; len as usize];
                reader.read_exact(&mut chunk).ok()?;
                orientation(&chunk)
            });
        (
            u32::try_from(size.width).ok()?,
            u32::try_from(size.height).ok()?,
            orientation,
        )
    };
    if w == 0 || h == 0 {
        return None;
    }
    let orientation = orientation.map_or(1, Orientation::to_exif);
    if orientation >= 5 {
        std::mem::swap(&mut w, &mut h);
    }
    Some((w, h, orientation))
}

fn orientation(chunk: &[u8]) -> Option<Orientation> {
    Orientation::from_exif_chunk(chunk.strip_prefix(b"Exif\0\0").unwrap_or(chunk))
}

// JPEG permits any number of FF fill bytes before a marker. Read SOF and
// APP1 in the same traversal so their interpretation cannot drift apart.
fn jpeg(mut reader: impl Read) -> io::Result<(u32, u32, Option<Orientation>)> {
    let mut size = (0, 0);
    let mut rotation = None;
    let mut segment = Vec::new();
    loop {
        let mut byte = [0];
        reader.read_exact(&mut byte)?;
        if byte[0] != 0xff {
            return Err(io::ErrorKind::InvalidData.into());
        }
        while byte[0] == 0xff {
            reader.read_exact(&mut byte)?;
        }
        match byte[0] {
            0xda | 0xd9 => return Ok((size.0, size.1, rotation)),
            0x01 | 0xd0..=0xd7 => continue, // stand-alone markers
            0 | 0xd8 => return Err(io::ErrorKind::InvalidData.into()),
            _ => (),
        }
        let mut len = [0; 2];
        reader.read_exact(&mut len)?;
        let len = u16::from_be_bytes(len)
            .checked_sub(2)
            .ok_or(io::ErrorKind::InvalidData)?;
        segment.resize(usize::from(len), 0);
        reader.read_exact(&mut segment)?;
        match byte[0] {
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf if segment.len() >= 5 => {
                let h = u16::from_be_bytes([segment[1], segment[2]]);
                let w = u16::from_be_bytes([segment[3], segment[4]]);
                size = (u32::from(w), u32::from(h));
            }
            0xe1 if rotation.is_none() => rotation = orientation(&segment),
            _ => (),
        }
    }
}

// Locate the EXIF payload without allocating from an untrusted chunk size.
// The encoder must strip metadata, including mirror-only EXIF transforms
// which cannot be detected by comparing dimensions.
pub(super) fn exif_chunk(
    reader: &mut (impl Read + Seek),
    kind: ImageType,
) -> io::Result<Option<u32>> {
    let start = match kind {
        ImageType::Png => 8,
        ImageType::Webp => 12,
        // imagesize already honours the AVIF container's irot.
        _ => return Ok(None),
    };
    let end = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(start))?;
    let mut offset = start;
    while offset < end {
        let (mut size, mut tag) = ([0; 4], [0; 4]);
        let (len, padding) = if kind == ImageType::Png {
            reader.read_exact(&mut size)?;
            reader.read_exact(&mut tag)?;
            if &tag == b"IEND" {
                return Ok(None);
            }
            (u32::from_be_bytes(size), 4)
        } else {
            reader.read_exact(&mut tag)?;
            reader.read_exact(&mut size)?;
            let len = u32::from_le_bytes(size);
            (len, len % 2)
        };
        if &tag == b"EXIF" || &tag == b"eXIf" {
            return Ok(Some(len));
        }
        let skip = u64::from(len) + u64::from(padding);
        offset += 8 + skip;
        if offset > end {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        reader.seek_relative(i64::from(len) + i64::from(padding))?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn jpeg_header_budget_stops_before_distant_sof() -> io::Result<()> {
        let jpeg = include_bytes!("../../tests/fixtures/wide.jpeg");
        let mut file = tempfile::tempfile()?;
        file.write_all(&jpeg[..2])?;
        // Large APP2 segments followed by otherwise readable dimensions.
        let mut segment = vec![0; 65537];
        segment[..4].copy_from_slice(&[0xff, 0xe2, 0xff, 0xff]);
        for _ in 0..65 {
            file.write_all(&segment)?;
        }
        file.write_all(&jpeg[2..])?;
        file.rewind()?;
        assert_eq!(dimensions(&file), None);
        assert!(file.stream_position()? < file.metadata()?.len());
        Ok(())
    }
}
