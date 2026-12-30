//! Header-only dimensions. JPEG's full image decoder buffers the entire input,
//! so read only the markers before the first scan and pass TIFF data to image.
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;

use super::heif::{self, Check};
use image::metadata::Orientation;
use imagesize::ImageType;

const HEADER_LIMIT: u64 = 4 * 1024 * 1024;
// Bound work independently of file length and the EXIF allocation. Large
// individual IDAT and RIFF bodies are skipped with a seek.
pub(super) const MAX_CHUNKS: usize = 4096;

// A data-only event can be a standalone truncate or a paused copy. Check
// terminal markers or declared lengths without disturbing the probe offset.
pub(super) fn complete(file: &std::fs::File, size: u64) -> bool {
    let mut head = [0; 12];
    let mut tail = [0; 12];
    if size < 12
        || file.read_exact_at(&mut head, 0).is_err()
        || file.read_exact_at(&mut tail, size - 12).is_err()
    {
        return false;
    }
    if head.starts_with(&[255, 216]) {
        jpeg_complete(file).unwrap_or(false)
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        matches!(png_status(file, size, &tail), PngStatus::Complete)
    } else if matches!(&head[..6], b"GIF87a" | b"GIF89a") {
        tail.ends_with(b";") && gif_complete(file, size).unwrap_or(false)
    } else if webp_header(&head, size) {
        super::webp::complete(file, size)
    } else if super::jxl::signature(&head) {
        let mut source = file;
        let complete = super::jxl::probe(&mut source, true).is_ok();
        source.rewind().is_ok() && complete
    } else {
        let mut source = file;
        &head[4..8] == b"ftyp"
            && matches!(
                heif::geometry(&mut source, Check::CompleteOriginal),
                Ok(Some(_))
            )
            && source.rewind().is_ok()
    }
}

fn webp_header(head: &[u8; 12], size: u64) -> bool {
    head.starts_with(b"RIFF")
        && &head[8..] == b"WEBP"
        && u64::from(u32::from_le_bytes(
            head[4..8].try_into().expect("RIFF length"),
        )) + 8
            == size
}

pub(super) fn is_webp(file: &std::fs::File, size: u64) -> bool {
    let mut head = [0; 12];
    file.read_exact_at(&mut head, 0).is_ok() && webp_header(&head, size)
}

pub(super) enum PngStatus {
    Complete,
    Invalid,
    ChunkLimit,
}

// An ancillary chunk can contain an entire IEND, including its CRC. Check
// both the suffix and the chunk boundaries. Only the offline quality report
// distinguishes a budget stop from a failed completion check.
pub(super) fn png_status(file: &std::fs::File, size: u64, suffix: &[u8]) -> PngStatus {
    if !suffix.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82") {
        return PngStatus::Invalid;
    }
    let mut offset = 8;
    let mut image = false;
    for index in 0..MAX_CHUNKS {
        let mut header = [0; 8];
        if file.read_exact_at(&mut header, offset).is_err() {
            return PngStatus::Invalid;
        }
        let length = u32::from_be_bytes(header[..4].try_into().expect("chunk length"));
        offset += 12 + u64::from(length);
        if offset > size {
            return PngStatus::Invalid;
        }
        match &header[4..] {
            b"IHDR" if index == 0 && length == 13 => (),
            b"IEND" if image && length == 0 && offset == size => return PngStatus::Complete,
            b"IHDR" | b"IEND" => return PngStatus::Invalid,
            _ if index == 0 => return PngStatus::Invalid,
            b"IDAT" if length > 0 => image = true,
            _ => (),
        }
    }
    if size - offset < 12 {
        PngStatus::Invalid
    } else {
        PngStatus::ChunkLimit
    }
}

// The trailer byte is legal in palettes, extensions and compressed data.
// Walk the block structure only for orphaned data events. Defer oversized
// or ambiguous streams to close-write or atomic move.
fn gif_complete(file: &std::fs::File, size: u64) -> io::Result<bool> {
    fn byte(reader: &mut impl Read) -> io::Result<u8> {
        let mut value = [0];
        reader.read_exact(&mut value)?;
        Ok(value[0])
    }
    fn palette(flags: u8) -> i64 {
        if flags & 0x80 == 0 {
            0
        } else {
            6 << (flags & 7)
        }
    }
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(10))?;
    let global = palette(byte(&mut reader)?);
    reader.seek_relative(2 + global)?;
    let mut image = false;
    let mut remaining = 262_144; // up to 255 bytes per data sub-block
    for _ in 0..MAX_CHUNKS {
        let block = byte(&mut reader)?;
        match block {
            0x3b => {
                let at_end = reader.stream_position()? == size;
                reader.rewind()?;
                return Ok(image && at_end);
            }
            0x21 => reader.seek_relative(1)?, // extension label
            0x2c => {
                let mut descriptor = [0; 9];
                reader.read_exact(&mut descriptor)?;
                if descriptor[4..6] == [0, 0] || descriptor[6..8] == [0, 0] {
                    return Ok(false);
                }
                reader.seek_relative(palette(descriptor[8]))?;
                if !(2..=8).contains(&byte(&mut reader)?) {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
        let mut payload = false;
        loop {
            let length = byte(&mut reader)?;
            if length == 0 {
                break;
            }
            if remaining == 0 {
                return Ok(false);
            }
            remaining -= 1;
            reader.seek_relative(i64::from(length))?;
            payload = true;
        }
        if block == 0x2c {
            if !payload {
                return Ok(false);
            }
            image = true;
        }
    }
    Ok(false)
}

// This exceptional check is only for a stable data event without close.
// An APP1 thumbnail can itself end at EOF. Consume the outer scan header
// first, then skip escaped bytes and length-delimited segments between scans.
fn jpeg_complete(file: &std::fs::File) -> io::Result<bool> {
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(2))?;
    jpeg(reader.by_ref().take(HEADER_LIMIT))?;
    let mut scan = reader.by_ref().take(64 * 1024 * 1024);
    loop {
        let bytes = scan.fill_buf()?;
        if bytes.is_empty() {
            return Ok(false);
        }
        let Some(pos) = bytes.iter().position(|&b| b == 0xff) else {
            let n = bytes.len();
            scan.consume(n);
            continue;
        };
        scan.consume(pos + 1);
        let mut marker = [0xff];
        while marker[0] == 0xff {
            scan.read_exact(&mut marker)?;
        }
        match marker[0] {
            0xd9 => {
                reader.rewind()?;
                return Ok(true);
            }
            0 | 1 | 0xd0..=0xd7 => {}
            0xd8 => return Ok(false),
            _ => {
                let mut len = [0; 2];
                scan.read_exact(&mut len)?;
                let Some(payload) = u16::from_be_bytes(len).checked_sub(2) else {
                    return Ok(false);
                };
                io::copy(&mut scan.by_ref().take(u64::from(payload)), &mut io::sink())?;
            }
        }
    }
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
    // Limit read-ahead when large chunks force a seek on every header.
    let mut reader = BufReader::with_capacity(1024, input);
    if super::jxl::signature(reader.fill_buf().ok()?) {
        return super::jxl::probe(reader, false).ok();
    }
    let kind = imagesize::reader_type(&mut reader).ok()?;
    if matches!(kind, ImageType::Heif(_)) {
        return Some(heif::geometry(&mut reader, Check::Header).ok()??.display);
    }
    let (mut w, mut h, orientation) = if kind == ImageType::Jpeg {
        reader.seek(SeekFrom::Start(2)).ok()?;
        jpeg(reader.take(HEADER_LIMIT)).ok()?
    } else {
        let size = kind.reader_size(&mut reader).ok()?;
        let orientation = if let Some(len) = exif_chunk(&mut reader, kind).ok()? {
            if u64::from(len) > HEADER_LIMIT {
                return None;
            }
            let mut chunk = vec![0; len as usize];
            reader.read_exact(&mut chunk).ok()?;
            orientation(&chunk)
        } else {
            None
        };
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
            0x01 | 0xd0..=0xd7 => continue, // stand-alone markers
            0 | 0xd8 | 0xd9 => return Err(io::ErrorKind::InvalidData.into()),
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
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
                if segment.len() >= 6
                    && segment[5] > 0
                    && segment.len() == 6 + 3 * usize::from(segment[5]) =>
            {
                let h = u16::from_be_bytes([segment[1], segment[2]]);
                let w = u16::from_be_bytes([segment[3], segment[4]]);
                size = (u32::from(w), u32::from(h));
            }
            0xda => {
                if size.0 == 0
                    || size.1 == 0
                    || !matches!(segment.first(), Some(1..=4))
                    || segment.len() != 4 + 2 * usize::from(segment[0])
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                return Ok((size.0, size.1, rotation));
            }
            0xe1 if rotation.is_none() => rotation = orientation(&segment),
            _ => (),
        }
    }
}

// Failure to finish the search must not be treated as orientation 1.
fn exif_chunk(reader: &mut (impl Read + Seek), kind: ImageType) -> io::Result<Option<u32>> {
    let start = match kind {
        ImageType::Png => 8,
        ImageType::Webp => 12,
        _ => return Ok(None),
    };
    let end = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(start))?;
    let mut offset = start;
    for _ in 0..MAX_CHUNKS {
        if offset == end {
            return Ok(None);
        }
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
        let skip = u64::from(len) + u64::from(padding);
        offset += 8 + skip;
        if offset > end {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if &tag == b"EXIF" || &tag == b"eXIf" {
            return Ok(Some(len));
        }
        reader.seek_relative(i64::from(len) + i64::from(padding))?;
    }
    if offset == end {
        Ok(None)
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct Counting<R> {
        inner: R,
        bytes: usize,
        seeks: usize,
    }
    impl<R: Read> Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.bytes += n;
            Ok(n)
        }
    }
    impl<R: Seek> Seek for Counting<R> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.seeks += 1;
            self.inner.seek(position)
        }
    }

    #[test]
    fn chunk_budget_stops_before_distant_exif_but_skips_large_bodies() -> io::Result<()> {
        const LARGE: u32 = 64 * 1024 * 1024;
        for (image, at, png) in [
            (
                include_bytes!("../../tests/fixtures/rotated.png").as_slice(),
                33,
                true,
            ),
            (
                include_bytes!("../../tests/fixtures/rotated.webp").as_slice(),
                30,
                false,
            ),
        ] {
            let (prefix, rest) = image.split_at(at);
            let mut file = tempfile::tempfile()?;
            file.write_all(prefix)?;
            if png {
                file.write_all(&LARGE.to_be_bytes())?;
                file.write_all(b"ruSt")?;
                file.seek_relative(i64::from(LARGE))?;
                // CRC32 of the private ancillary type and 64 MiB of zeros.
                file.write_all(&0x5fb5_6e82_u32.to_be_bytes())?;
            } else {
                file.write_all(b"JUNK")?;
                file.write_all(&LARGE.to_le_bytes())?;
                file.seek_relative(i64::from(LARGE))?;
            }
            file.write_all(rest)?;
            if !png {
                file.seek(SeekFrom::Start(4))?;
                file.write_all(
                    &(LARGE + u32::try_from(image.len()).expect("small")).to_le_bytes(),
                )?;
            }
            file.rewind()?;
            let mut sparse = Counting {
                inner: file,
                bytes: 0,
                seeks: 0,
            };
            assert_eq!(dimensions(&mut sparse)?, Some((16, 32, 6)));
            assert!(
                sparse.bytes <= 16 * 1024 && sparse.seeks <= 12,
                "{} bytes, {} seeks",
                sparse.bytes,
                sparse.seeks
            );

            // Pad the same originals with many tiny chunks ahead of EXIF.
            let mut bytes = prefix.to_vec();
            let chunk = if png {
                b"\0\0\0\0ruSt\0\0\0\0".as_slice()
            } else {
                b"JUNK\0\0\0\0".as_slice()
            };
            bytes.extend(chunk.repeat(4 * MAX_CHUNKS));
            bytes.extend(rest);
            if !png {
                let len = u32::try_from(bytes.len() - 8).expect("small");
                bytes[4..8].copy_from_slice(&len.to_le_bytes());
            }
            let mut crowded = Counting {
                inner: io::Cursor::new(bytes),
                bytes: 0,
                seeks: 0,
            };
            assert_eq!(dimensions(&mut crowded)?, None);
            assert!(crowded.bytes <= MAX_CHUNKS * 12 + 8192 && crowded.seeks <= MAX_CHUNKS + 8);
        }
        Ok(())
    }

    #[test]
    fn presized_webp_prefixes_need_frame_data_beyond_dimensions() -> io::Result<()> {
        let lossless = include_bytes!("../../tests/fixtures/lossless.webp").as_slice();
        let lossy = include_bytes!("../../tests/fixtures/lossy.webp").as_slice();
        // A genuine 1×1 lossless red pixel has four zero dimension bytes.
        let pixel = [
            82, 73, 70, 70, 28, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 76, 15, 0, 0, 0, 47, 0, 0, 0,
            0, 7, 16, 253, 143, 254, 7, 34, 162, 255, 1, 0,
        ];
        for bytes in [lossless, lossy, &pixel] {
            let size = bytes.len() as u64;
            let mut file = tempfile::tempfile()?;
            file.set_len(size)?;
            let mut premature = Vec::new();
            for (prefix, byte) in bytes.iter().enumerate() {
                if bytes[prefix..].iter().any(|&b| b != 0) && complete(&file, size) {
                    premature.push(prefix);
                }
                file.write_all(&[*byte])?;
            }
            assert!(premature.is_empty(), "published prefixes {premature:?}");
            assert!(complete(&file, size));
        }
        Ok(())
    }

    #[test]
    fn webp_completion_checks_frame_headers_and_allows_extended_originals() -> io::Result<()> {
        let lossless = include_bytes!("../../tests/fixtures/lossless.webp").as_slice();
        let lossy = include_bytes!("../../tests/fixtures/lossy.webp").as_slice();
        let extended = include_bytes!("../../tests/fixtures/rotated.webp").as_slice();
        for bytes in [lossless, lossy, extended] {
            let mut file = tempfile::tempfile()?;
            file.write_all(bytes)?;
            assert!(complete(&file, bytes.len() as u64));
        }
        for (bytes, at, mask) in [
            (lossless, 20, 1),  // VP8L signature
            (lossless, 24, 32), // VP8L version
            (lossy, 20, 1),     // interframe
            (lossy, 23, 1),     // keyframe start code
            (lossy, 22, 128),   // first partition past chunk
        ] {
            let mut file = tempfile::tempfile()?;
            file.write_all(bytes)?;
            file.write_all_at(&[bytes[at] ^ mask], at as u64)?;
            assert!(
                !complete(&file, bytes.len() as u64),
                "invalid header at byte {at}"
            );
        }
        Ok(())
    }

    #[test]
    fn animated_webp_checks_nested_frames_with_one_chunk_budget() -> io::Result<()> {
        let image = include_bytes!("../../tests/fixtures/lossless.webp");
        let mut bytes =
            b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\x1f\0\0\x0f\0\0ANIM\x06\0\0\0\0\0\0\0\0\0"
                .to_vec();
        bytes.extend(b"ANMF");
        bytes.extend(
            u32::try_from(16 + image.len() - 12)
                .expect("frame")
                .to_le_bytes(),
        );
        bytes.extend(b"\0\0\0\0\0\0\x1f\0\0\x0f\0\0\x64\0\0\0");
        let frame = bytes.len();
        bytes.extend(&image[12..]);
        let file = tempfile::tempfile()?;
        let check = |bytes: &mut [u8]| -> io::Result<bool> {
            let size = u32::try_from(bytes.len() - 8).expect("size").to_le_bytes();
            bytes[4..8].copy_from_slice(&size);
            file.write_all_at(bytes, 0)?;
            Ok(complete(&file, bytes.len() as u64))
        };
        assert!(check(&mut bytes)?);
        file.write_all_at(&[0], (frame + 8) as u64)?;
        assert!(!complete(&file, file.metadata()?.len()));
        bytes.extend(b"JUNK\0\0\0\0".repeat(MAX_CHUNKS - 3));
        assert!(!check(&mut bytes)?);
        Ok(())
    }

    #[test]
    fn avif_completion_requires_each_extent_inside_one_media_payload() -> io::Result<()> {
        let avif = include_bytes!("../../tests/fixtures/wide.avif");
        let locate = |tag: &[u8]| avif.windows(4).position(|p| p == tag).expect("box");
        let media = locate(b"mdat") - 4;
        let base = locate(b"iloc") + 16; // four-byte base offset of the single extent
        let first = u32::try_from(media + 8).expect("small fixture");
        let second = u32::try_from(avif.len() + 8).expect("small fixture");
        let mut file = tempfile::tempfile()?;
        file.write_all(avif)?;
        file.write_all(&avif[media..])?;
        let size = file.metadata()?.len();
        for (offset, expected) in [
            (first, true),
            (second, true),
            (first + 1, false),  // spans the next box header
            (second - 1, false), // starts in a box header
            (second + 1, false), // runs past EOF
        ] {
            file.write_all_at(&offset.to_be_bytes(), base as u64)?;
            assert_eq!(complete(&file, size), expected, "primary at {offset}");
        }
        file.write_all_at(&first.to_be_bytes(), base as u64)?;
        file.set_len(size - 1)?;
        assert!(!complete(&file, size - 1), "truncated second box");
        Ok(())
    }

    #[test]
    fn gif_palette_and_extension_bytes_cannot_end_an_open_copy() -> io::Result<()> {
        let mut gif = include_bytes!("../../tests/fixtures/wide.gif").to_vec();
        gif[18] = b';'; // last channel of the global palette
        let comment = b"\x21\xfe\x03ab;\0";
        gif.splice(19..19, comment.iter().copied());
        let mut file = tempfile::tempfile()?;
        for (i, byte) in gif.iter().enumerate() {
            file.seek(SeekFrom::End(0))?;
            file.write_all(&[*byte])?;
            assert_eq!(
                complete(&file, file.metadata()?.len()),
                i + 1 == gif.len(),
                "at {} bytes require a GIF image block and a trailer outside its payload",
                i + 1
            );
        }
        file.set_len(19)?;
        file.seek(SeekFrom::End(0))?;
        file.write_all(b";")?;
        assert!(!complete(&file, 20), "trailer without image");
        Ok(())
    }

    #[test]
    fn png_end_bytes_inside_a_chunk_cannot_end_an_open_copy() -> io::Result<()> {
        let png = include_bytes!("../../tests/fixtures/rotated.png");
        let mut file = tempfile::tempfile()?;
        file.write_all(&png[..33])?; // signature and IHDR
        file.write_all(b"\0\0\0\x10ruSt")?;
        file.write_all(&png[png.len() - 12..])?;
        assert!(
            !complete(&file, file.metadata()?.len()),
            "walk chunk boundaries before accepting IEND"
        );
        Ok(())
    }

    #[test]
    fn standalone_completion_requires_the_full_image() -> io::Result<()> {
        for bytes in [
            include_bytes!("../../tests/fixtures/wide.jpeg").as_slice(),
            include_bytes!("../../tests/fixtures/wide.gif"),
            include_bytes!("../../tests/fixtures/rotated.png"),
            include_bytes!("../../tests/fixtures/lossy.webp"),
            include_bytes!("../../tests/fixtures/wide.avif"),
        ] {
            let mut file = tempfile::tempfile()?;
            for length in [12, bytes.len() / 2, bytes.len() - 1, bytes.len()] {
                file.rewind()?;
                file.write_all(&bytes[..length])?;
                assert_eq!(
                    complete(&file, file.metadata()?.len()),
                    length == bytes.len(),
                    "header {:?} at {length}",
                    &bytes[..8]
                );
            }
        }
        Ok(())
    }

    #[test]
    fn an_outer_eoi_requires_a_complete_outer_scan_header() -> io::Result<()> {
        let jpeg = include_bytes!("../../tests/fixtures/wide.jpeg");
        let sos = jpeg.windows(2).position(|p| p == [255, 218]).expect("SOS");
        for input in [
            [&jpeg[..sos], &[255, 217]].concat(),
            [&jpeg[..sos + 2], &[0, 2, 255, 217]].concat(),
            [&jpeg[..jpeg.len() - 2], &[255, 225, 0, 4, 255, 217]].concat(),
        ] {
            for padding in [b"".as_slice(), b"padding"] {
                let mut file = tempfile::tempfile()?;
                file.write_all(&input)?;
                file.write_all(padding)?;
                assert!(!complete(&file, file.metadata()?.len()));
            }
        }
        Ok(())
    }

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
