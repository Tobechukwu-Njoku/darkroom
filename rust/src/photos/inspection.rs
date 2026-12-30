//! Bounded metadata extraction, independent of reporting and site configuration.
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::os::unix::fs::FileExt;

use super::{captions, files::Stamp, metadata, quality, webp};

const MAX_FILE: u64 = 64 * 1024 * 1024;
const INVALID: &str = "malformed or incomplete image";
const LIMIT: &str = "inspection limit";

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub(super) struct Metadata {
    pub exif: Option<exif::Exif>,
    pub blocks: BTreeSet<&'static str>,
    pub captions: captions::Captions,
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    Gallery { read_captions: bool },
    Staged { read_captions: bool },
}

pub(super) fn extract(file: &File, source: Source) -> Result<Metadata> {
    let stamp = Stamp::read(file).map_err(|_| "unreadable file")?;
    if stamp.size > MAX_FILE {
        return Err(LIMIT);
    }
    let mut bytes = vec![0; usize::try_from(stamp.size).map_err(|_| LIMIT)?];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|_| "unreadable file")?;
    let mut result = Metadata::default();
    if let Some(body) = bytes.strip_prefix(b"\xff\xd8") {
        let read_captions = match source {
            Source::Gallery { read_captions } | Source::Staged { read_captions } => read_captions,
        };
        result.jpeg(body, read_captions)?;
    } else if let Some(body) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        if !metadata::complete(file, stamp.size) {
            return Err(INVALID);
        }
        result.chunks(body, true)?;
    } else if metadata::is_webp(file, stamp.size) {
        if !webp::confirm(file, stamp.size) {
            if !matches!(source, Source::Staged { .. }) {
                return Err(INVALID);
            }
            confirm_large_vp8(&bytes)?;
        }
        result.chunks(&bytes[12..], false)?;
    } else if super::jxl::signature(&bytes) {
        super::jxl::inspect(&bytes, &mut result).map_err(|error| match error.kind() {
            io::ErrorKind::FileTooLarge => LIMIT,
            _ => INVALID,
        })?;
    } else if bytes.get(4..8) == Some(b"ftyp") {
        result.heif(&bytes, source)?;
    } else {
        return Err("unsupported or malformed image");
    }
    if !matches!(metadata::dimensions(Cursor::new(bytes)), Ok(Some(_))) {
        return Err(INVALID);
    }
    if Stamp::read(file).ok() != Some(stamp) {
        return Err("file changed");
    }
    Ok(result)
}

// Only offline reports can spend the quality check's single-frame budget.
// Recheck the entire container and the coded dimensions before decoding.
fn confirm_large_vp8(bytes: &[u8]) -> Result<()> {
    let frame = webp::still(bytes, true).ok_or(INVALID)?;
    let vp8 = frame.vp8.ok_or(INVALID)?;
    let pixels = u64::from(frame.size.0) * u64::from(frame.size.1);
    if pixels > quality::MAX_PIXELS || vp8.len() > webp::CONFIRM_BYTES as usize {
        return Err(LIMIT);
    }
    if pixels <= webp::CONFIRM_PIXELS || !vp8.ends_with(&[0; 3]) {
        return Err(INVALID);
    }
    // A zero-filled token partition can decode even in a preallocated file.
    let tokens = &vp8[webp::token_offset(vp8) as usize..];
    if tokens.iter().all(|&b| b == 0) {
        return Err(INVALID);
    }
    quality::decode(bytes, image::ImageFormat::WebP, frame.size).map_err(|error| match error {
        quality::Problem::Limit => LIMIT,
        _ => INVALID,
    })
}

// An idat box can hold any item data. Exempt only complete,
// non-overlapping HEVC grid descriptors that account for every byte.
// The container probe has already checked each extent against this box.
fn grid_descriptors(file: &heifer::HeifFile<'_>, mut data: &[u8]) -> bool {
    use heifer_isobmff::boxes::{ConstructionMethod, Grid};

    let mut descriptors = Vec::new();
    for item in &file.items {
        let Some(location) = &item.location else {
            continue;
        };
        if location.construction_method != ConstructionMethod::Idat {
            continue;
        }
        let [extent] = location.extents.as_slice() else {
            return false;
        };
        if item.item_type.0 != *b"grid" {
            return false;
        }
        descriptors.push((extent.offset, extent.length, item.id));
    }
    descriptors.sort_unstable();
    let mut covered = 0;
    for (offset, length, id) in descriptors {
        let size = match (data.get(1), length) {
            (Some(0), 8) => 8,
            (Some(1), 12) => 12,
            _ => return false,
        };
        let Some(description) = data.split_off(..size) else {
            return false;
        };
        let Ok(grid) = Grid::parse(description) else {
            return false;
        };
        let tiles = file.referenced_items(id, b"dimg");
        if offset != covered
            || grid.output_width == 0
            || grid.output_height == 0
            || file.image_size(id).ok().flatten() != Some((grid.output_width, grid.output_height))
            || tiles.len() != usize::from(grid.rows) * usize::from(grid.columns)
            || !tiles
                .iter()
                .all(|&tile| file.item(tile).is_ok_and(|t| t.item_type.0 == *b"hvc1"))
        {
            return false;
        }
        covered += length;
    }
    covered > 0 && data.is_empty()
}

impl Metadata {
    pub(super) fn jxl_box(&mut self, tag: &[u8], data: &[u8]) -> io::Result<()> {
        let invalid = io::ErrorKind::InvalidData;
        let mut decoded = Vec::new();
        let (tag, data) = if tag == b"brob" {
            let (kind, compressed) = data.split_at_checked(4).ok_or(invalid)?;
            // Only EXIF requires reading values. Report the presence of
            // other private blocks without inflating arbitrary payloads.
            if kind == b"Exif" {
                const MAX: u64 = 256 * 1024 + 10;
                brotli::Decompressor::new(compressed, 4096)
                    .take(MAX + 1)
                    .read_to_end(&mut decoded)?;
                if decoded.len() as u64 > MAX {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
            }
            (kind, decoded.as_slice())
        } else {
            (tag, data)
        };
        match tag {
            b"Exif" => {
                let tiff = heifer_isobmff::exif_tiff(data).ok_or(invalid)?;
                self.exif(tiff).map_err(|reason| match reason {
                    LIMIT => io::ErrorKind::FileTooLarge,
                    _ => invalid,
                })?;
            }
            b"xml " => {
                self.blocks.insert("XMP");
            }
            _ => {
                self.blocks.insert("application metadata");
            }
        }
        Ok(())
    }

    // Check all metadata items, including those attached to thumbnails or
    // lacking a reference. Only the primary's EXIF belongs in a gallery.
    fn heif(&mut self, bytes: &[u8], source: Source) -> Result<()> {
        let (file, _, codec) = super::heif::parse(bytes).map_err(|_| INVALID)?;
        // XML, UUID and other private boxes can live outside the item
        // table. Report their presence without interpreting the contents.
        for outer in heifer_isobmff::BoxIter::new(bytes) {
            let outer = outer.map_err(|_| INVALID)?;
            match &outer.header.box_type.0 {
                b"ftyp" | b"mdat" | b"free" | b"skip" => (),
                b"meta" => {
                    for child in
                        heifer_isobmff::BoxIter::new(outer.content.get(4..).ok_or(INVALID)?)
                    {
                        let child = child.map_err(|_| INVALID)?;
                        let tag = &child.header.box_type.0;
                        if tag == b"idat"
                            && codec == super::heif::Codec::Hevc
                            && grid_descriptors(&file, child.content)
                        {
                            continue;
                        }
                        if !matches!(
                            tag,
                            b"hdlr" | b"pitm" | b"iloc" | b"iinf" | b"iprp" | b"iref" | b"dinf"
                        ) {
                            self.blocks.insert("application metadata");
                        }
                    }
                }
                _ => {
                    self.blocks.insert("application metadata");
                }
            }
        }
        for property in &file.properties {
            if let heifer_isobmff::boxes::Property::Unknown(tag, _) = property
                && !matches!(&tag.0, b"av1C" | b"pasp")
            {
                self.blocks.insert("application metadata");
            }
        }
        for item in &file.items {
            let kind = match &item.item_type.0 {
                b"av01" | b"hvc1" | b"grid" => continue,
                b"Exif" => {
                    if matches!(source, Source::Gallery { .. })
                        && !file
                            .referenced_items(item.id, b"cdsc")
                            .contains(&file.primary_id)
                    {
                        continue;
                    }
                    if file.stored_size(item.id).map_err(|_| INVALID)? > 256 * 1024 + 10 {
                        return Err(LIMIT);
                    }
                    let data = file.item_data(item.id).map_err(|_| INVALID)?;
                    self.exif(heifer_isobmff::exif_tiff(&data).ok_or(INVALID)?)?;
                    continue;
                }
                b"mime" if item.content_type.as_deref() == Some("application/rdf+xml") => "XMP",
                b"iptc" => "IPTC/Photoshop",
                _ => "application metadata",
            };
            self.blocks.insert(kind);
        }
        Ok(())
    }

    // Compare whole seconds on the camera clock. Validate calendar and clock
    // ranges too, since the EXIF parser checks only the field's syntax.
    pub(super) fn date_taken(&self) -> Option<time::PrimitiveDateTime> {
        let field = self
            .exif
            .as_ref()?
            .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)?;
        let exif::Value::Ascii(parts) = &field.value else {
            return None;
        };
        let [raw] = parts.as_slice() else {
            return None;
        };
        let date = exif::DateTime::from_ascii(raw).ok()?;
        if raw.len() != 19 || date.year == 0 {
            return None;
        }
        time::Date::from_calendar_date(i32::from(date.year), date.month.try_into().ok()?, date.day)
            .ok()?
            .with_hms(date.hour, date.minute, date.second)
            .ok()
    }

    fn exif(&mut self, payload: &[u8]) -> Result<()> {
        if self.exif.is_some() {
            return Err("multiple EXIF blocks");
        }
        let data = payload.strip_prefix(b"Exif\0\0").unwrap_or(payload);
        check_budget(data)?;
        self.exif = Some(
            exif::Reader::new()
                .read_raw(data.to_vec())
                .map_err(|_| "malformed EXIF")?,
        );
        Ok(())
    }

    // A first-match container reader can miss APP1 after another APP1 or
    // between progressive scans. Skip stuffed bytes and restart markers.
    fn jpeg(&mut self, mut bytes: &[u8], read_captions: bool) -> Result<()> {
        let mut packets = captions::Packets::default();
        let mut scan = false;
        let mut image = false;
        let mut segments = 0;
        loop {
            if scan {
                let n = bytes.iter().position(|&b| b == 0xff).ok_or(INVALID)?;
                image |= n > 0;
                bytes = &bytes[n..];
            }
            bytes = bytes.strip_prefix(&[0xff]).ok_or(INVALID)?;
            while let Some(rest) = bytes.strip_prefix(&[0xff]) {
                bytes = rest;
            }
            let (&marker, rest) = bytes.split_first().ok_or(INVALID)?;
            bytes = rest;
            match marker {
                0 | 0xd0..=0xd7 if scan => continue,
                0xd9 if image && bytes.is_empty() => {
                    self.captions = packets.parse(self.blocks.contains("XMP"));
                    return Ok(());
                }
                0..=0xbf | 0xd0..=0xd9 => return Err(INVALID),
                _ => (),
            }
            segments += 1;
            if segments > metadata::MAX_CHUNKS {
                return Err(LIMIT);
            }
            let len = usize::from(u16::from_be_bytes(*bytes.first_chunk().ok_or(INVALID)?));
            let body = bytes.get(2..len).ok_or(INVALID)?;
            bytes = &bytes[len..];
            scan = marker == 0xda;
            if read_captions {
                packets.record(marker, body);
            }
            let category = match marker {
                0xe1 if body.starts_with(b"Exif\0\0") => {
                    self.exif(body)?;
                    continue;
                }
                0xe1 if body.starts_with(b"Exif") => return Err("malformed EXIF"),
                0xe1 if body.starts_with(b"http://ns.adobe.com/") => "XMP",
                0xed => "IPTC/Photoshop",
                0xfe => "comment",
                0xe0 if body.starts_with(b"JFIF\0") => continue,
                0xe2 if body.starts_with(b"ICC_PROFILE\0") => continue,
                0xee if body.starts_with(b"Adobe") => continue,
                0xe0..=0xef => "application metadata",
                _ => continue,
            };
            self.blocks.insert(category);
        }
    }

    // Completion checks validate image framing. Walk *all* outer chunks,
    // including metadata after the pixel payload. Never inflate text or XML.
    fn chunks(&mut self, mut bytes: &[u8], png: bool) -> Result<()> {
        let mut flags = 0;
        for index in 0..=metadata::MAX_CHUNKS {
            if bytes.is_empty() {
                if !png
                    && ((flags & 8 != 0) != self.exif.is_some()
                        || (flags & 4 != 0) != self.blocks.contains("XMP"))
                {
                    return Err("inconsistent WebP metadata flags");
                }
                return Ok(());
            }
            if index == metadata::MAX_CHUNKS {
                break;
            }
            let header = bytes.get(..8).ok_or(INVALID)?;
            let (tag, len, trailer) = if png {
                let len = u32::from_be_bytes(*header.first_chunk().ok_or(INVALID)?);
                (&header[4..], len, 4)
            } else {
                let len = u32::from_le_bytes(*header.last_chunk().ok_or(INVALID)?);
                (&header[..4], len, len % 2)
            };
            let (body, rest) = bytes[8..].split_at_checked(len as usize).ok_or(INVALID)?;
            if png
                && crc32fast::hash(&bytes[4..8 + body.len()])
                    != u32::from_be_bytes(*rest.first_chunk().ok_or(INVALID)?)
            {
                return Err("invalid PNG checksum");
            }
            bytes = rest.get(trailer as usize..).ok_or(INVALID)?;
            match tag {
                b"eXIf" | b"EXIF" => self.exif(body)?,
                b"VP8X" if !png => flags = *body.first().ok_or(INVALID)?,
                b"ANIM" | b"ANMF" | b"acTL" | b"fcTL" | b"fdAT" => {
                    return Err("unsupported animation");
                }
                b"XMP " => {
                    self.blocks.insert("XMP");
                }
                b"tEXt" | b"iTXt" | b"zTXt" => {
                    self.blocks.insert("PNG text");
                }
                b"tIME" => {
                    self.blocks.insert("timestamp");
                }
                _ => (),
            }
        }
        Err(LIMIT)
    }
}

// A small TIFF can alias the same large value thousands of times. Bound
// total components and directory visits BEFORE asking the EXIF parser to
// materialise fields. It handles value offsets, field types and tag contexts.
fn check_budget(data: &[u8]) -> Result<()> {
    const BAD: &str = "malformed EXIF";
    if data.len() > 256 * 1024 {
        return Err(LIMIT);
    }
    let (short, long) = match data.get(..4) {
        Some(b"II*\0") => (
            u16::from_le_bytes as fn(_) -> u16,
            u32::from_le_bytes as fn(_) -> u32,
        ),
        Some(b"MM\0*") => (
            u16::from_be_bytes as fn(_) -> u16,
            u32::from_be_bytes as fn(_) -> u32,
        ),
        _ => return Err(BAD),
    };
    let mut directories = vec![long(*data[4..].first_chunk().ok_or(BAD)?)];
    let mut components = 256 * 1024_u32;
    let mut fields = 1024usize;
    let mut remaining = 16usize;
    while let Some(offset) = directories.pop() {
        remaining = remaining.checked_sub(1).ok_or(LIMIT)?;
        let dir = data
            .get(offset as usize..)
            .filter(|_| offset >= 8)
            .ok_or(BAD)?;
        let count = usize::from(short(*dir.first_chunk().ok_or(BAD)?));
        if count == 0 {
            return Err(BAD);
        }
        fields = fields.checked_sub(count).ok_or(LIMIT)?;
        let (entries, tail) = dir[2..].split_at_checked(count * 12).ok_or(BAD)?;
        for entry in entries.as_chunks::<12>().0 {
            let tag = short([entry[0], entry[1]]);
            let kind = short([entry[2], entry[3]]);
            let n = long(*entry[4..].first_chunk().ok_or(BAD)?);
            if !(1..=12).contains(&kind) || n == 0 {
                return Err(BAD);
            }
            components = components.checked_sub(n).ok_or(LIMIT)?;
            match tag {
                0x8769 | 0x8825 | 0xa005 if kind == 4 && n == 1 => {
                    directories.push(long(*entry.last_chunk().ok_or(BAD)?));
                }
                0x8769 | 0x8825 | 0xa005 => return Err(BAD),
                0x014a => return Err("unsupported SubIFDs"),
                _ => (),
            }
        }
        let next = long(*tail.first_chunk().ok_or(BAD)?);
        if next != 0 {
            directories.push(next);
        }
    }
    Ok(())
}
