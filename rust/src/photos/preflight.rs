//! Offline only. Nothing here loads site settings, publishes or starts workers.
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use exif::{Context, Tag};
use rustix::fs::{Dir, FileType};

use super::{files, inspection};

const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 100_000;

/// Report relative paths and categories only. Return 0 for no findings,
/// 1 for findings and 2 for any gap in the inspection.
///
/// # Errors
/// Returns an error if traversal or output fails.
pub fn check_metadata(root: &Path, mut out: impl Write) -> io::Result<u8> {
    let mut report = Report::default();
    report.walk(&files::staging_root(root)?, Path::new(""), 0, &mut out)?;
    if report.checked == 0 && report.incomplete == 0 {
        writeln!(out, "incomplete: no originals found")?;
        return Ok(2);
    }
    writeln!(
        out,
        "{} inspected, {} flagged, {} incomplete",
        report.checked, report.flagged, report.incomplete
    )?;
    Ok(if report.incomplete > 0 {
        2
    } else {
        u8::from(report.flagged > 0)
    })
}

#[derive(Default)]
struct Report {
    entries: usize,
    checked: usize,
    flagged: usize,
    incomplete: usize,
}

impl Report {
    #[expect(
        clippy::unnecessary_debug_formatting,
        reason = "quote untrusted filenames and escape controls"
    )]
    fn walk(
        &mut self,
        dir: &File,
        path: &Path,
        depth: usize,
        out: &mut impl Write,
    ) -> io::Result<()> {
        for item in Dir::read_from(dir)? {
            let item = item?;
            let name = item.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                continue;
            }
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                writeln!(out, "incomplete: entry limit exceeded")?;
                self.incomplete += 1;
                return Ok(());
            }
            let relative = path.join(OsStr::from_bytes(name));
            let result = match item.file_name().to_str() {
                Ok(name) if files::valid(name) => match files::relative_type(dir, name) {
                    Ok(FileType::Directory) if depth == MAX_DEPTH => Err("depth limit"),
                    Ok(FileType::Directory) => match files::open(dir, name, true) {
                        Ok(child) => {
                            self.walk(&child, &relative, depth + 1, out)?;
                            if self.entries > MAX_ENTRIES {
                                return Ok(());
                            }
                            continue;
                        }
                        Err(_) => Err("unreadable directory"),
                    },
                    Ok(FileType::RegularFile) => inspect(dir, name),
                    Ok(_) => Err("link or special file"),
                    Err(_) => Err("unreadable entry"),
                },
                _ => Err("hidden or invalid name"),
            };
            match result {
                Ok(categories) => {
                    self.checked += 1;
                    if !categories.is_empty() {
                        self.flagged += 1;
                        writeln!(out, "{relative:?} flagged: {}", categories.join(", "))?;
                    }
                }
                Err(reason) => {
                    self.incomplete += 1;
                    writeln!(out, "{relative:?} incomplete: {reason}")?;
                }
            }
        }
        Ok(())
    }
}

fn inspect(dir: &File, name: &str) -> Result<Vec<&'static str>, &'static str> {
    let extension = name.rsplit_once('.').ok_or("unsupported file")?.1;
    if !["jpg", "jpeg", "png", "webp"]
        .iter()
        .any(|s| extension.eq_ignore_ascii_case(s))
    {
        return Err("unsupported file");
    }
    let file = files::open(dir, name, false).map_err(|_| "unreadable file")?;
    let mut metadata = inspection::extract(&file, false)?;
    if let Some(exif) = metadata.exif {
        for field in exif.fields() {
            // Named tags include their directory. Exporters can put the same
            // sensitive number in either the TIFF or the EXIF directory.
            let finding = match field.tag {
                Tag(Context::Tiff | Context::Exif, n) => {
                    category(Tag(Context::Tiff, n)).or_else(|| category(Tag(Context::Exif, n)))
                }
                tag => category(tag),
            };
            metadata.blocks.extend(finding);
        }
    }
    Ok(metadata.blocks.into_iter().collect())
}

fn category(tag: Tag) -> Option<&'static str> {
    Some(match tag {
        Tag(Context::Gps, _) | Tag(_, 0x8825) => "GPS",
        Tag::CameraOwnerName | Tag::Artist | Tag::Copyright => "owner/creator",
        Tag::BodySerialNumber | Tag::LensSerialNumber => "serial number",
        Tag::ImageUniqueID => "image ID",
        Tag::DateTime | Tag::DateTimeOriginal | Tag::DateTimeDigitized => "timestamp",
        Tag::MakerNote => "maker notes",
        // Windows XP title, comment, author, keywords and subject.
        Tag::UserComment | Tag::ImageDescription | Tag(_, 0x9c9b..=0x9c9f) => "free text",
        Tag(_, 0x02bc) => "XMP",
        Tag(_, 0x83bb | 0x8649) => "IPTC/Photoshop",
        _ => return None,
    })
}
