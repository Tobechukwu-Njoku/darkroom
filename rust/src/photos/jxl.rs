//! One full-canvas SDR frame. Keep ancillary boxes out of the decoder:
//! they can contain compressed metadata, including after the last frame.
use std::{
    borrow::Cow,
    fs::File,
    io::{self, Cursor, ErrorKind, Read, Seek, SeekFrom},
    ops::Range,
    os::unix::fs::FileExt,
};

use image::RgbaImage;
use jxl_bitstream::Bitstream;
use jxl_oxide::{
    AllocTracker, EnumColourEncoding, FrameHeader, ImageHeader, InitializeResult, JxlImage,
    JxlThreadPool, RenderingIntent,
    color::{ColourEncoding, ColourSpace, TransferFunction},
    image::BitDepth,
};
use jxl_oxide_common::Bundle;

use super::{
    colour,
    metadata::{Dimensions, MAX_CHUNKS},
};

const SIGNATURE: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";
const INVALID: ErrorKind = ErrorKind::InvalidData;
const LIMIT: ErrorKind = ErrorKind::FileTooLarge;

pub(super) fn matches(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("jxl"))
}

pub(super) fn signature(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xff\x0a") || bytes.starts_with(SIGNATURE)
}

// Browser fallback and original MIME are selected by filename. Never let
// a different extension bypass JPEG XL's verified-copy requirement.
pub(super) fn check_extension(file: &File, size: u64, path: &str) -> io::Result<()> {
    let mut header = [0; SIGNATURE.len()];
    let len = usize::try_from(size)
        .unwrap_or(usize::MAX)
        .min(header.len());
    file.read_exact_at(&mut header[..len], 0)?;
    if signature(&header[..len]) != matches(path) {
        return Err(INVALID.into());
    }
    Ok(())
}

struct Parts {
    segments: Vec<Range<usize>>,
    boxes: Vec<([u8; 4], Range<usize>)>,
}

impl Parts {
    // Walk by offset, including for the small discovery probe. A split
    // codestream must have increasing indices and exactly one last part.
    fn read(mut reader: impl Read + Seek) -> io::Result<Self> {
        let len = usize::try_from(reader.seek(SeekFrom::End(0))?).map_err(|_| LIMIT)?;
        if len > 128 * 1024 * 1024 {
            return Err(LIMIT.into());
        }
        reader.rewind()?;
        let mut buf = [0; 32];
        reader.read_exact(&mut buf[..12])?;
        let mut parts = Self {
            segments: Vec::new(),
            boxes: Vec::new(),
        };
        if buf.starts_with(b"\xff\x0a") {
            parts.segments.push(0..len);
            return Ok(parts);
        }
        if !buf.starts_with(SIGNATURE) {
            return Err(INVALID.into());
        }
        let mut pos = 12;
        let mut end = false;
        for index in 0..MAX_CHUNKS {
            if pos == len {
                return if end { Ok(parts) } else { Err(INVALID.into()) };
            }
            reader.seek(SeekFrom::Start(pos as u64))?;
            let size = (len - pos).min(buf.len());
            reader.read_exact(&mut buf[..size])?;
            let header = heifer_isobmff::read_box_header(&buf[..size]).map_err(|_| INVALID)?;
            let offset = usize::try_from(header.header_size).map_err(|_| INVALID)?;
            let start = pos + offset;
            let length = header.size.unwrap_or((len - pos) as u64);
            if length > (len - pos) as u64 {
                return Err(INVALID.into());
            }
            pos += usize::try_from(length).map_err(|_| INVALID)?;
            let tag = header.box_type.0;
            match &tag {
                b"ftyp" if index == 0 && pos - start == 12 => {
                    if &buf[offset..offset + 12] != b"jxl \0\0\0\0jxl " {
                        return Err(INVALID.into());
                    }
                }
                b"ftyp" | b"JXL " => return Err(INVALID.into()),
                _ if index == 0 => return Err(INVALID.into()),
                b"jxlc" if parts.segments.is_empty() => {
                    parts.segments.push(start..pos);
                    end = true;
                }
                b"jxlp" if !end && pos - start >= 4 => {
                    let id = u32::from_be_bytes(buf[offset..offset + 4].try_into().expect("index"));
                    if (id & 0x7fff_ffff) as usize != parts.segments.len() {
                        return Err(INVALID.into());
                    }
                    end = id >> 31 != 0;
                    parts.segments.push(start + 4..pos);
                }
                b"jxll" if index == 1 && pos - start == 1 && matches!(buf[offset], 5 | 10) => (),
                b"jxlp" | b"jxlc" | b"jxll" => return Err(INVALID.into()),
                _ => parts.boxes.push((tag, start..pos)),
            }
        }
        Err(LIMIT.into())
    }

    fn stream<'a>(&self, bytes: &'a [u8]) -> Cow<'a, [u8]> {
        if let [range] = self.segments.as_slice() {
            return Cow::Borrowed(&bytes[range.clone()]);
        }
        let mut data = Vec::with_capacity(self.segments.iter().map(Range::len).sum());
        for range in &self.segments {
            data.extend_from_slice(&bytes[range.clone()]);
        }
        Cow::Owned(data)
    }
}

fn dimensions(header: &ImageHeader) -> Dimensions {
    (
        header.width_with_orientation(),
        header.height_with_orientation(),
        u8::try_from(header.metadata.orientation).expect("three bits plus one"),
    )
}

// Ordinary discovery only needs the image header. A quiet write without
// close also needs a complete table of contents ending exactly at EOF.
pub(super) fn probe(mut reader: impl Read + Seek, complete: bool) -> io::Result<Dimensions> {
    let parts = Parts::read(&mut reader)?;
    let size = parts.segments.iter().map(Range::len).sum::<usize>();
    let limit = if complete { 8 * 1024 * 1024 } else { 64 * 1024 };
    let mut prefix = vec![0; size.min(limit)];
    let mut remaining = prefix.as_mut_slice();
    for range in parts.segments {
        if remaining.is_empty() {
            break;
        }
        reader.seek(SeekFrom::Start(range.start as u64))?;
        let (part, rest) = remaining.split_at_mut(remaining.len().min(range.len()));
        reader.read_exact(part)?;
        remaining = rest;
    }
    if complete {
        return Ok(validate(&prefix, size)?.layout);
    }
    let header = ImageHeader::parse(&mut Bitstream::new(&prefix), ()).map_err(|_| INVALID)?;
    Ok(dimensions(&header))
}

// The grid allocation tracker does not cover ICC expansion. Bound both
// encoded length and the leading base-128 decoded-length field first.
fn skip_profile(bits: &mut Bitstream<'_>) -> io::Result<()> {
    if bits.clone().read_u64().map_err(|_| INVALID)? > colour::MAX_PROFILE as u64 {
        return Err(LIMIT.into());
    }
    let data = jxl_color::icc::read_icc(bits).map_err(|_| INVALID)?;
    let mut length = 0usize;
    for (index, &byte) in data.iter().take(4).enumerate() {
        length |= usize::from(byte & 127) << (7 * index);
        if byte < 128 && length <= colour::MAX_PROFILE {
            return Ok(());
        }
    }
    Err(LIMIT.into())
}

struct Still {
    layout: Dimensions,
    named: bool,
    payload_start: usize,
}

fn validate(data: &[u8], size: usize) -> io::Result<Still> {
    let mut bits = Bitstream::new(data);
    let header = ImageHeader::parse(&mut bits, ()).map_err(|_| INVALID)?;
    let meta = &header.metadata;
    let (w, h, _) = dimensions(&header);
    if w.max(h) > 32_768 || u64::from(w) * u64::from(h) > 26_000_000 {
        return Err(LIMIT.into());
    }
    let supported = |depth| {
        matches!(
            depth,
            BitDepth::IntegerSample {
                bits_per_sample: 1..=16
            }
        )
    };
    if meta.animation.is_some()
        || meta.preview.is_some()
        || !supported(meta.bit_depth)
        || meta.ec_info.len() > 1
        || meta
            .ec_info
            .iter()
            .any(|ec| ec.alpha_associated() != Some(false) || !supported(ec.bit_depth))
        || !matches!(
            meta.colour_encoding.colour_space(),
            ColourSpace::Rgb | ColourSpace::Grey
        )
        || matches!(&meta.colour_encoding, ColourEncoding::Enum(e) if e.is_hdr() || e.tf == TransferFunction::Unknown)
    {
        return Err(ErrorKind::Unsupported.into());
    }
    if meta.colour_encoding.want_icc() {
        skip_profile(&mut bits)?;
    }
    bits.zero_pad_to_byte().map_err(|_| INVALID)?;
    let frame = FrameHeader::parse(&mut bits, &header).map_err(|_| INVALID)?;
    if !frame.is_last || !frame.is_keyframe() || frame.have_crop {
        return Err(ErrorKind::Unsupported.into());
    }
    let toc = jxl_frame::data::Toc::parse(&mut bits, &frame).map_err(|_| INVALID)?;
    let payload_start = bits.num_read_bits() / 8;
    if payload_start + toc.total_byte_size() != size {
        return Err(INVALID.into());
    }
    let named = !frame.name.is_empty() || meta.ec_info.iter().any(|ec| !ec.name.is_empty());
    Ok(Still {
        layout: dimensions(&header),
        named,
        payload_start,
    })
}

pub(super) fn inspect(bytes: &[u8], metadata: &mut super::inspection::Metadata) -> io::Result<()> {
    let parts = Parts::read(Cursor::new(bytes))?;
    let data = parts.stream(bytes);
    if validate(&data, data.len())?.named {
        metadata.blocks.insert("free text");
    }
    for (tag, range) in parts.boxes {
        metadata.jxl_box(&tag, &bytes[range])?;
    }
    Ok(())
}

fn decode_error(error: &(dyn std::error::Error + 'static)) -> ErrorKind {
    let mut cause = Some(error);
    while let Some(err) = cause {
        if err.is::<jxl_grid::OutOfMemory>() {
            return LIMIT;
        }
        cause = err.source();
    }
    INVALID
}

pub(super) fn decode(
    bytes: &[u8],
    expected: Option<Dimensions>,
    budget: usize,
) -> io::Result<RgbaImage> {
    let parts = Parts::read(Cursor::new(bytes))?;
    let data = parts.stream(bytes);
    let Still {
        layout,
        payload_start,
        ..
    } = validate(&data, data.len())?;
    if expected.is_some_and(|value| value != layout) {
        return Err(INVALID.into());
    }
    let (w, h, _) = layout;
    let output = w as usize * h as usize * 4;
    let tracker = AllocTracker::with_limit(budget.checked_sub(output).ok_or(LIMIT)?);
    // Supply the whole header once so incremental initialization cannot
    // repeatedly decompress an ICC profile for each short read.
    let mut decoder = JxlImage::builder()
        .pool(JxlThreadPool::none())
        .alloc_tracker(tracker)
        .build_uninit();
    let (header, payload) = data.split_at(payload_start);
    if decoder.feed_bytes(header).map_err(|_| INVALID)? != header.len() {
        return Err(INVALID.into());
    }
    let InitializeResult::Initialized(mut image) =
        decoder.try_init().map_err(|e| decode_error(&*e))?
    else {
        return Err(INVALID.into());
    };
    if image.feed_bytes(payload).map_err(|e| decode_error(&*e))? != payload.len() {
        return Err(INVALID.into());
    }
    image.finalize().map_err(|_| INVALID)?;
    if !image.is_loading_done()
        || image.num_loaded_frames() != 1
        || image.num_loaded_keyframes() != 1
    {
        return Err(INVALID.into());
    }
    if image.image_header().metadata.colour_encoding.want_icc() {
        colour::profile(image.original_icc(), colour::Colour::Icc16)?;
    }
    if image.hdr_type().is_some() {
        return Err(ErrorKind::Unsupported.into());
    }
    // The renderer transforms at floating-point precision and its stream
    // applies codestream orientation. EXIF orientation is informational.
    image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
    let frame = image.render_frame(0).map_err(|e| decode_error(&*e))?;
    let mut stream = frame.stream();
    if (stream.width(), stream.height()) != (w, h) || !matches!(stream.channels(), 3 | 4) {
        return Err(INVALID.into());
    }
    let mut pixels = RgbaImage::new(w, h);
    let channels = stream.channels() as usize;
    let mut row = vec![0; w as usize * channels];
    for dest in pixels.as_mut().chunks_exact_mut(w as usize * 4) {
        if stream.write_to_buffer(&mut row) != row.len() {
            return Err(INVALID.into());
        }
        for (pixel, sample) in dest
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(row.chunks_exact(channels))
        {
            pixel[3] = 255;
            pixel[..channels].copy_from_slice(sample);
        }
    }
    Ok(pixels)
}
