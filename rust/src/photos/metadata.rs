//! Header-only dimensions. JPEG's full image decoder buffers the entire input,
//! so read only the markers before the first scan and pass TIFF data to image.
use std::io::{self, BufReader, Read, Seek, SeekFrom};

use image::metadata::Orientation;
use imagesize::ImageType;

const HEADER_LIMIT: u64 = 4 * 1024 * 1024;

// A data-only event can be a standalone truncate or a paused copy. Check
// terminal markers or declared lengths without disturbing the probe offset.
pub(super) fn complete(file: &std::fs::File, size: u64) -> bool {
    use std::os::unix::fs::FileExt;
    let mut head = [0; 12];
    let mut tail = [0; 12];
    if size < 12
        || file.read_exact_at(&mut head, 0).is_err()
        || file.read_exact_at(&mut tail, size - 12).is_err()
    {
        return false;
    }
    if head.starts_with(&[255, 216]) {
        tail.ends_with(&[255, 217]) || jpeg_trailer(file, size).unwrap_or(false)
    } else if head.starts_with(b"\x89PNG") {
        tail == *b"\0\0\0\0IEND\xaeB\x60\x82"
    } else if head.starts_with(b"GIF") {
        tail.ends_with(b";")
    } else if head.starts_with(b"RIFF") && &head[8..] == b"WEBP" {
        u64::from(u32::from_le_bytes(
            head[4..8].try_into().expect("RIFF length"),
        )) + 8
            == size
    } else {
        let mut source = file;
        &head[4..8] == b"ftyp"
            && matches!(super::avif::geometry(&mut source, true), Ok(Some(_)))
            && source.rewind().is_ok()
    }
}

// A standalone truncate may leave some padding after EOI. Only look for
// that marker after SOS, never inside an embedded EXIF thumbnail.
fn jpeg_trailer(file: &std::fs::File, size: u64) -> io::Result<bool> {
    use std::os::unix::fs::FileExt;
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(2))?;
    jpeg(reader.by_ref().take(HEADER_LIMIT))?;
    let scan = reader.stream_position()?;
    reader.rewind()?;
    let length = usize::try_from(size.saturating_sub(scan).min(65536)).expect("bounded trailer");
    let mut bytes = vec![0; length];
    file.read_exact_at(&mut bytes, size - length as u64)?;
    Ok(bytes.windows(2).any(|p| p == [255, 217]))
}

pub(super) type Dimensions = (u32, u32, u8);

// Some format probes treat a failed read as an absent optional tag, even
// returning plausible dimensions. Capture failures below the parser so only
// malformed bytes (including a normal EOF) can yield a cacheable fallback.
struct Checked<R> {
    input: R,
    failure: Option<io::Error>,
}

impl<R> Checked<R> {
    fn checked<T>(&mut self, mut operation: impl FnMut(&mut R) -> io::Result<T>) -> io::Result<T> {
        loop {
            match operation(&mut self.input) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    let kind = e.kind();
                    self.failure.get_or_insert(e);
                    return Err(kind.into());
                }
                Ok(value) => return Ok(value),
            }
        }
    }
}

impl<R: Read> Read for Checked<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.checked(|input| input.read(bytes))
    }
}

impl<R: Seek> Seek for Checked<R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.checked(|input| input.seek(position))
    }
}

pub(super) fn dimensions(input: impl Read + Seek) -> io::Result<Option<Dimensions>> {
    let mut checked = Checked {
        input,
        failure: None,
    };
    let result = parse(&mut checked);
    checked.failure.map_or(Ok(result), Err)
}

fn parse(input: impl Read + Seek) -> Option<Dimensions> {
    let mut reader = BufReader::new(input);
    let kind = imagesize::reader_type(&mut reader).ok()?;
    if matches!(kind, ImageType::Heif(_)) {
        return super::avif::geometry(&mut reader, false).ok().flatten();
    }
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
        assert_eq!(dimensions(&file)?, None);
        assert!(file.stream_position()? < file.metadata()?.len());
        Ok(())
    }
}
