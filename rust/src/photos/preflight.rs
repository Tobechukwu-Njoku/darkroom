//! Offline only. Nothing here loads site settings, publishes or starts workers.
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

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
    let report = metadata_report(root, &mut out, None)?;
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

// Only the publication check with caption import enabled needs this. Never
// retain any actual text or read an original a third time for descriptions.
pub(crate) struct CaptionFields {
    pub title: bool,
    pub description: bool,
}

pub(crate) type CaptionIndex = HashMap<PathBuf, CaptionFields>;

pub(crate) fn metadata_report(
    root: &Path,
    mut out: impl Write,
    mut captions: Option<&mut CaptionIndex>,
) -> io::Result<MetadataReport> {
    let mut report = MetadataReport::default();
    walk(root, |relative, entry| {
        report.record(relative, entry, &mut out, captions.as_deref_mut())
    })?;
    Ok(report)
}

#[derive(Default)]
pub(crate) struct MetadataReport {
    pub checked: usize,
    pub flagged: usize,
    pub gps: usize,
    pub incomplete: usize,
}

impl MetadataReport {
    #[expect(
        clippy::unnecessary_debug_formatting,
        reason = "quote untrusted filenames and escape controls"
    )]
    fn record(
        &mut self,
        relative: &Path,
        entry: Entry<'_>,
        out: &mut impl Write,
        captions: Option<&mut CaptionIndex>,
    ) -> io::Result<()> {
        let result = match entry {
            Entry::File(dir, name) => {
                let read_captions = captions.is_some() && !super::has_subject(name);
                inspect(dir, name, read_captions)
            }
            Entry::Special => Err("link or special file"),
            Entry::Hidden => Err("hidden or invalid name"),
            Entry::Incomplete(reason) => Err(reason),
            Entry::Limit => {
                self.incomplete += 1;
                return writeln!(out, "incomplete: entry limit exceeded");
            }
        };
        match result {
            Ok((categories, fields)) => {
                if let Some(index) = captions
                    && (fields.title || fields.description)
                {
                    index.insert(relative.to_owned(), fields);
                }
                self.checked += 1;
                self.gps += usize::from(categories.contains(&"GPS"));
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
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Entry<'a> {
    File(&'a File, &'a str),
    Hidden,
    Special,
    Incomplete(&'static str),
    Limit,
}

/// Only a regular file gets an openable parent/name pair. Keep the same
/// traversal limits for both reports while letting each choose what to flag.
pub(super) fn walk(
    root: &Path,
    mut visit: impl FnMut(&Path, Entry<'_>) -> io::Result<()>,
) -> io::Result<()> {
    fn descend(
        dir: &File,
        path: &Path,
        depth: usize,
        entries: &mut usize,
        visit: &mut impl FnMut(&Path, Entry<'_>) -> io::Result<()>,
    ) -> io::Result<()> {
        for item in Dir::read_from(dir)? {
            let item = item?;
            let name = item.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                continue;
            }
            *entries += 1;
            if *entries > MAX_ENTRIES {
                return visit(path, Entry::Limit);
            }
            let relative = path.join(OsStr::from_bytes(name));
            let entry = match item.file_name().to_str() {
                Ok(name) if files::valid(name) => match files::relative_type(dir, name) {
                    Ok(FileType::Directory) if depth == MAX_DEPTH => {
                        Entry::Incomplete("depth limit")
                    }
                    Ok(FileType::Directory) => match files::open(dir, name, true) {
                        Ok(child) => {
                            descend(&child, &relative, depth + 1, entries, visit)?;
                            if *entries > MAX_ENTRIES {
                                return Ok(());
                            }
                            continue;
                        }
                        Err(_) => Entry::Incomplete("unreadable directory"),
                    },
                    Ok(FileType::RegularFile) => Entry::File(dir, name),
                    Ok(_) => Entry::Special,
                    Err(_) => Entry::Incomplete("unreadable entry"),
                },
                _ if name.starts_with(b".") => Entry::Hidden,
                _ => Entry::Incomplete("hidden or invalid name"),
            };
            visit(&relative, entry)?;
        }
        Ok(())
    }

    descend(
        &files::staging_root(root)?,
        Path::new(""),
        0,
        &mut 0,
        &mut visit,
    )
}

fn inspect(
    dir: &File,
    name: &str,
    read_captions: bool,
) -> Result<(Vec<&'static str>, CaptionFields), &'static str> {
    let extension = name.rsplit_once('.').ok_or("unsupported file")?.1;
    if !["jpg", "jpeg", "png", "webp"]
        .iter()
        .any(|s| extension.eq_ignore_ascii_case(s))
    {
        return Err("unsupported file");
    }
    let file = files::open(dir, name, false).map_err(|_| "unreadable file")?;
    let mut metadata = inspection::extract(&file, inspection::Source::Staged { read_captions })?;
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
    let fields = CaptionFields {
        title: metadata.captions.title.is_some(),
        description: metadata.captions.description.is_some(),
    };
    Ok((metadata.blocks.into_iter().collect(), fields))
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
