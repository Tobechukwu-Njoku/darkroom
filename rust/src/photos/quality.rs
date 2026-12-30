//! Offline checks for staged photos. Only the caller's private writer sees names.
use std::fs::File;
use std::io::{self, Cursor, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

use image::{ImageDecoder, ImageFormat, ImageReader};

use super::{
    Duplicates,
    files::{self, Stamp},
    is_image, metadata,
    preflight::{self, Entry},
    webp,
};

const SMALL_BELOW: u32 = 800;
const MAX_FILE: u64 = 64 * 1024 * 1024;
pub(super) const MAX_PIXELS: u64 = 50_000_000;

/// Aggregate counts only. Small photos are a subset of inspected photos.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct QualityReport {
    pub inspected: usize,
    pub small: usize,
    pub unreadable: usize,
    pub unsupported: usize,
    pub incomplete: usize,
}

impl QualityReport {
    /// 0 clean, 1 advice or problems, 2 incomplete (including an empty folder).
    #[must_use]
    pub fn status(&self) -> u8 {
        if self.incomplete > 0 {
            2
        } else {
            u8::from(self.small > 0 || self.unreadable > 0 || self.unsupported > 0)
        }
    }
}

/// Check a stable staging tree, writing private details to `out`. Use
/// [`io::sink()`] to collect just the counts, without retaining filenames.
///
/// # Errors
/// Returns an error if the directory cannot be traversed or the report cannot be written.
pub fn check_quality(root: &Path, mut out: impl Write) -> io::Result<QualityReport> {
    let mut report = quality_report(root, &mut out, None, |_| {})?;
    if report == QualityReport::default() {
        report.incomplete += 1;
        writeln!(
            out,
            "incomplete: no photos found. Check the folder and file extensions."
        )?;
    }
    writeln!(
        out,
        "{} inspected, {} small, {} unreadable, {} unsupported, {} incomplete",
        report.inspected, report.small, report.unreadable, report.unsupported, report.incomplete
    )?;
    Ok(report)
}

// Return the counts before the standalone CLI folds an empty tree into incomplete.
#[expect(
    clippy::unnecessary_debug_formatting,
    reason = "escape untrusted filenames"
)]
pub(crate) fn quality_report(
    root: &Path,
    mut out: impl Write,
    mut duplicates: Option<&mut Duplicates>,
    mut inspected: impl FnMut(&Path),
) -> io::Result<QualityReport> {
    if root.as_os_str().is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut report = QualityReport::default();
    let root = files::staging_root(root)?;
    preflight::walk(&root, |path, entry| {
        let result = match entry {
            Entry::Limit => {
                report.incomplete += 1;
                return writeln!(
                    out,
                    "incomplete: entry limit exceeded. Check smaller folders separately."
                );
            }
            Entry::Incomplete(reason) => {
                report.incomplete += 1;
                return writeln!(
                    out,
                    "{path:?} incomplete: {reason}. Check the name, access and folder depth."
                );
            }
            Entry::File(dir, name) if is_image(name) => inspect(dir, name, |stamp, bytes| {
                if let Some(index) = &mut duplicates {
                    index.record(&root, path, stamp, bytes);
                }
            }),
            Entry::File(_, name) if photo_extension(name) => Err(Problem::Unsupported),
            Entry::Hidden | Entry::Special | Entry::File(..) => return Ok(()),
        };
        match result {
            Ok((w, h)) => {
                inspected(path);
                report.inspected += 1;
                if w.max(h) < SMALL_BELOW {
                    report.small += 1;
                    writeln!(
                        out,
                        "{path:?} advice: small ({w}×{h}). For a sharper view, export at least {SMALL_BELOW} px on the long edge if available."
                    )?;
                }
            }
            Err(Problem::Unreadable) => {
                report.unreadable += 1;
                writeln!(
                    out,
                    "{path:?} unreadable or corrupt: check permissions, finish copying or export a fresh copy."
                )?;
            }
            Err(Problem::Unsupported) => {
                report.unsupported += 1;
                writeln!(
                    out,
                    "{path:?} unsupported format or mismatched extension: export as JPEG, PNG or WebP."
                )?;
            }
            Err(Problem::Limit) => {
                report.incomplete += 1;
                writeln!(
                    out,
                    "{path:?} incomplete: inspection limit. Try a smaller export."
                )?;
            }
            Err(Problem::Changed) => {
                report.incomplete += 1;
                writeln!(
                    out,
                    "{path:?} incomplete: file changed. Check again after copying."
                )?;
            }
        }
        Ok(())
    })?;
    Ok(report)
}

// Recognise common camera and editor files without guessing about arbitrary
// documents, Lightroom sidecars, album descriptions or other non-photo files.
fn photo_extension(name: &str) -> bool {
    const OTHER: &[&str] = &[
        "tif", "tiff", "bmp", "jp2", "jpe", "jfif", "psd", "psb", "raw", "dng", "arw", "cr2",
        "cr3", "crw", "nef", "nrw", "raf", "orf", "rw2", "pef", "srw", "x3f",
    ];
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| OTHER.contains(&ext.to_ascii_lowercase().as_str()))
}

pub(super) enum Problem {
    Unreadable,
    Unsupported,
    Limit,
    Changed,
}

fn inspect(
    dir: &File,
    name: &str,
    checked: impl FnOnce(Stamp, &[u8]),
) -> Result<(u32, u32), Problem> {
    let file = files::open(dir, name, false).map_err(|_| Problem::Unreadable)?;
    let stamp = Stamp::read(&file).map_err(|_| Problem::Unreadable)?;
    if stamp.size > MAX_FILE {
        return Err(Problem::Limit);
    }
    let mut bytes = vec![0; usize::try_from(stamp.size).map_err(|_| Problem::Limit)?];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|_| Problem::Unreadable)?;
    let result = verify(&file, name, &bytes);
    if Stamp::read(&file).ok() != Some(stamp) {
        return Err(Problem::Changed);
    }
    let dimensions = result?;
    checked(stamp, &bytes);
    Ok(dimensions)
}

fn decode_problem(kind: io::ErrorKind) -> Problem {
    match kind {
        io::ErrorKind::FileTooLarge => Problem::Limit,
        io::ErrorKind::Unsupported => Problem::Unsupported,
        _ => Problem::Unreadable,
    }
}

fn verify(file: &File, name: &str, bytes: &[u8]) -> Result<(u32, u32), Problem> {
    if super::jxl::signature(bytes) {
        if !super::jxl::matches(name) {
            return Err(Problem::Unsupported);
        }
        return super::jxl::decode(bytes, None, 256 * 1024 * 1024)
            .map(|image| image.dimensions())
            .map_err(|error| decode_problem(error.kind()));
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        let codec = super::heif::Codec::for_path(name).ok_or(Problem::Unsupported)?;
        let dimensions = metadata::dimensions(Cursor::new(bytes))
            .ok()
            .flatten()
            .ok_or(Problem::Unreadable)?;
        super::heif::decode(codec, bytes, dimensions, MAX_PIXELS, 256 * 1024 * 1024)
            .map_err(|error| decode_problem(error.kind()))?;
        return Ok((dimensions.0, dimensions.1));
    }
    let format = image::guess_format(bytes).map_err(|_| Problem::Unreadable)?;
    if ImageFormat::from_path(name).ok() != Some(format) {
        return Err(Problem::Unsupported);
    }
    let size = bytes.len() as u64;
    // The orientation probe has the same chunk budget. Check framing first
    // so a long but valid sequence of IDAT chunks isn't mistaken for damage.
    if format == ImageFormat::Png {
        match metadata::png_status(file, size, bytes) {
            metadata::PngStatus::Complete => (),
            metadata::PngStatus::Invalid => return Err(Problem::Unreadable),
            metadata::PngStatus::ChunkLimit => return Err(Problem::Limit),
        }
    }
    let (w, h, orientation) = metadata::dimensions(Cursor::new(bytes))
        .ok()
        .flatten()
        .ok_or(Problem::Unreadable)?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(Problem::Limit);
    }
    let raw = if orientation >= 5 { (h, w) } else { (w, h) };
    if format == ImageFormat::WebP {
        if bytes.get(12..16) == Some(b"VP8X") && bytes.get(20).is_some_and(|flags| flags & 2 != 0) {
            return (metadata::is_webp(file, size) && webp::confirm(file, size))
                .then_some((w, h))
                .ok_or(Problem::Unreadable);
        }
        if webp::frame(bytes, true) != Some(raw) {
            return Err(Problem::Unreadable);
        }
    } else if format != ImageFormat::Png && !metadata::complete(file, size) {
        return Err(Problem::Unreadable);
    }
    if format != ImageFormat::Gif {
        decode(bytes, format, raw)?;
    }
    Ok((w, h))
}

pub(super) fn decode(bytes: &[u8], format: ImageFormat, raw: (u32, u32)) -> Result<(), Problem> {
    let failure = |error| match error {
        image::ImageError::Limits(_) => Problem::Limit,
        _ => Problem::Unreadable,
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(raw.0);
    limits.max_image_height = Some(raw.1);
    // Bound ancillary data separately from the single decoded frame.
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(failure)?;
    if decoder.dimensions() != raw {
        return Err(Problem::Unreadable);
    }
    if decoder.total_bytes() > 256 * 1024 * 1024 {
        return Err(Problem::Limit);
    }
    image::DynamicImage::from_decoder(decoder).map_err(failure)?;
    Ok(())
}
