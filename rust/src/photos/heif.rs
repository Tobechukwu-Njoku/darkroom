//! Read the primary item's display properties. Derivatives also require
//! self-contained file-relative extents within the media payload.
use super::metadata::Dimensions;
use std::{
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

const MAX_META: u64 = 4 * 1024 * 1024;

mod hevc;
mod input;
pub(super) use input::{decode, parse};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Codec {
    Av1,
    Hevc,
}

impl Codec {
    pub fn for_path(path: &str) -> Option<Self> {
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "avif" => Some(Self::Av1),
            "heic" | "heif" => Some(Self::Hevc),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Geometry {
    primary: u32,
    coded: (u32, u32),
    // After crop and rotation, before correcting non-square pixel spacing.
    pixels: (u32, u32),
    pub display: Dimensions,
}

impl Geometry {
    // A decoder may ignore a clean aperture or reject it entirely. The
    // derivative must already have the expected pixels before transforms.
    pub fn matches_derivative(&self, expected: (u32, u32)) -> bool {
        self.coded == expected
            && self.pixels == expected
            && self.display == (expected.0, expected.1, 1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    Header,
    CompleteOriginal,
    Input,
    Derivative,
}

pub(super) fn geometry(
    reader: &mut (impl Read + Seek),
    check: Check,
) -> io::Result<Option<Geometry>> {
    let size = reader.seek(SeekFrom::End(0))?;
    let mut offset = 0;
    let mut metadata = None;
    let mut media = Vec::new();
    // Skip media by offset. Never allocate or loop according to the file size.
    for _ in 0..1024 {
        if offset == size {
            break;
        }
        if size - offset < 8 {
            return Ok(None);
        }
        let mut header = [0; 8];
        reader.seek(SeekFrom::Start(offset))?;
        reader.read_exact(&mut header)?;
        let mut length = u64::from(u32::from_be_bytes(
            header[..4].try_into().expect("box size"),
        ));
        let mut start = offset + 8;
        match length {
            0 => length = size - offset,
            1 => {
                if size - offset < 16 {
                    return Ok(None);
                }
                let mut large = [0; 8];
                reader.read_exact(&mut large)?;
                length = u64::from_be_bytes(large);
                start += 8;
            }
            _ => (),
        }
        if length < start - offset || length > size - offset {
            return Ok(None);
        }
        offset += length;
        match &header[4..] {
            b"ftyp" if check == Check::Input && (start > 16 || length > 4096) => return Ok(None),
            b"moov" | b"mini" if check == Check::Input => return Ok(None),
            b"meta" if metadata.is_none() && offset - start <= MAX_META => {
                let mut data = vec![0; usize::try_from(offset - start).expect("bounded metadata")];
                reader.read_exact(&mut data)?;
                metadata = Some(data);
            }
            b"meta" => return Ok(None),
            b"mdat" if check != Check::Header => media.push(start..offset),
            _ => (),
        }
    }
    if offset != size || (check == Check::Derivative && media.len() != 1) {
        return Ok(None);
    }
    let payloads = (check != Check::Header).then_some(media.as_slice());
    Ok(metadata.and_then(|meta| primary(&meta, payloads, check)))
}

fn number(data: &mut &[u8], width: usize) -> Option<u64> {
    let bytes = data.split_off(..width)?;
    Some(bytes.iter().fold(0, |n, &b| (n << 8) | u64::from(b)))
}

fn next_box<'a>(input: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let len = usize::try_from(number(input, 4)?).ok()?;
    let tag = input.split_off(..4)?;
    Some((tag, input.split_off(..len.checked_sub(8)?)?))
}

fn primary(mut meta: &[u8], media: Option<&[Range<u64>]>, check: Check) -> Option<Geometry> {
    let input = check == Check::Input;
    let mut inline = None;
    meta.split_off(..4)?; // FullBox version and flags
    let mut id = None;
    let mut locations = None;
    let mut properties = None;
    let mut infos = None;
    let mut references = false;
    while !meta.is_empty() {
        let (tag, mut data) = next_box(&mut meta)?;
        match tag {
            b"idat" if inline.is_none() && check != Check::Derivative => {
                inline = Some(data.len() as u64);
            }
            b"iinf" if input && infos.is_none() => infos = Some(data),
            b"iref" if input && !references => references = true,
            b"iinf" | b"iref" if input => return None,
            b"pitm" if id.is_none() => {
                let size = match data.split_off(..4)?[0] {
                    0 => 2,
                    1 => 4,
                    _ => return None,
                };
                id = Some(number(&mut data, size)?);
            }
            b"iloc" if locations.is_none() => locations = Some(data),
            b"iprp" if properties.is_none() => properties = Some(data),
            b"idat" | b"pitm" | b"iloc" | b"iprp" => return None,
            _ => (),
        }
    }
    let id = id?;
    if input {
        unique_items(infos?)?;
    }
    if let Some(media) = media {
        extents(locations?, id, media, input || inline.is_some(), inline)?;
    }
    display(properties?, id)
}

// The decoder keeps the first declaration for each ID. Never let that
// silently hide a metadata item or change which plane is decoded.
fn unique_items(mut infos: &[u8]) -> Option<()> {
    let version = infos.split_off(..4)?[0];
    let count = number(&mut infos, if version == 0 { 2 } else { 4 })?;
    let mut ids = std::collections::BTreeSet::new();
    if count > super::metadata::MAX_CHUNKS as u64 {
        return None;
    }
    for _ in 0..count {
        let (tag, mut item) = next_box(&mut infos)?;
        let width = match item.split_off(..4)?[0] {
            2 => 2,
            3 => 4,
            _ => return None,
        };
        if tag != b"infe" || !ids.insert(number(&mut item, width)?) || number(&mut item, 2)? != 0 {
            return None;
        }
    }
    infos.is_empty().then_some(())
}

fn extents(
    mut data: &[u8],
    id: u64,
    media: &[Range<u64>],
    input: bool,
    inline: Option<u64>,
) -> Option<()> {
    let version = data.split_off(..4)?[0];
    let id_size = match version {
        0 | 1 => 2,
        2 => 4,
        _ => return None,
    };
    let widths = data.split_off(..2)?;
    let [offset, length, base, index] = [
        widths[0] >> 4,
        widths[0] & 15,
        widths[1] >> 4,
        widths[1] & 15,
    ]
    .map(usize::from);
    if ![offset, length, base, index]
        .iter()
        .all(|n| matches!(n, 0 | 4 | 8))
        || length == 0
        || (version == 0 && index != 0)
    {
        return None;
    }
    let count = number(&mut data, id_size)?;
    let mut found = false;
    for _ in 0..count {
        let selected = number(&mut data, id_size)? == id;
        let construction = if version == 0 {
            0
        } else {
            number(&mut data, 2)?
        };
        let reference = number(&mut data, 2)?;
        let start = number(&mut data, base)?;
        let extents = number(&mut data, 2)?;
        if !selected && !input {
            data.split_off(
                ..usize::try_from(extents)
                    .ok()?
                    .checked_mul(index + offset + length)?,
            )?;
            continue;
        }
        if (selected && found) || construction > 1 || reference != 0 || extents == 0 {
            return None;
        }
        found |= selected;
        for _ in 0..extents {
            data.split_off(..index)?;
            let begin = start.checked_add(number(&mut data, offset)?)?;
            let bytes = number(&mut data, length)?;
            // Phone cameras commonly store grid descriptions relative to
            // the meta box's idat payload, with tile samples in mdat.
            if construction == 1 {
                if bytes == 0 || begin.checked_add(bytes)? > inline? {
                    return None;
                }
                continue;
            }
            // File order gives disjoint, sorted ranges. Each extent must fit
            // one payload, never spanning a box header or a gap between boxes.
            let payload = media.get(media.partition_point(|range| range.end <= begin))?;
            if bytes == 0 || begin < payload.start || begin.checked_add(bytes)? > payload.end {
                return None;
            }
        }
    }
    (found && data.is_empty()).then_some(())
}

// ipma indexes are one-based positions in ipco. The high bit says
// "essential" and is not part of the index. Only retain the primary entry.
fn associations(mut data: &[u8], id: u64, selected: &mut Option<Vec<usize>>) -> Option<()> {
    let full = data.split_off(..4)?;
    let id_size = match full[0] {
        0 => 2,
        1 => 4,
        _ => return None,
    };
    let (width, mask) = match &full[1..] {
        [0, 0, 0] => (1, 0x7f),
        [0, 0, 1] => (2, 0x7fff),
        _ => return None,
    };
    for _ in 0..number(&mut data, 4)? {
        let item = number(&mut data, id_size)?;
        let count = usize::from(data.split_off_first().copied()?);
        let mut entries = data.split_off(..count * width)?;
        if item != id {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        let mut indexes = Vec::with_capacity(count);
        while !entries.is_empty() {
            let index = usize::try_from(number(&mut entries, width)? & mask).ok()?;
            if index != 0 {
                indexes.push(index);
            }
        }
        indexes.sort_unstable();
        *selected = Some(indexes);
    }
    data.is_empty().then_some(())
}

fn display(mut properties: &[u8], id: u64) -> Option<Geometry> {
    let mut container = None;
    let mut selected = None;
    while !properties.is_empty() {
        let (tag, data) = next_box(&mut properties)?;
        match tag {
            b"ipco" if container.is_none() => container = Some(data),
            b"ipco" => return None,
            b"ipma" => associations(data, id, &mut selected)?,
            _ => (),
        }
    }
    let mut boxes = container?;
    let mut position = 0;
    let mut size = None;
    let mut aperture = None;
    let mut aspect = None;
    let mut rotation = None;
    let mut mirror = None;
    // At most 255 associations refer to at most 32,767 property positions.
    // Walk once, ignoring unrelated thumbnails and auxiliary images.
    for index in selected? {
        if index <= position {
            return None;
        }
        while position + 1 < index {
            next_box(&mut boxes)?;
            position += 1;
        }
        let (tag, data) = next_box(&mut boxes)?;
        position = index;
        match tag {
            b"ispe" if size.is_none() && data.len() == 12 => {
                size = Some((
                    u32::from_be_bytes(data[4..8].try_into().ok()?),
                    u32::from_be_bytes(data[8..].try_into().ok()?),
                ));
            }
            b"clap" if aperture.is_none() && data.len() == 32 => aperture = Some(data),
            b"pasp" if aspect.is_none() && data.len() == 8 => {
                let horizontal = u32::from_be_bytes(data[..4].try_into().ok()?);
                let vertical = u32::from_be_bytes(data[4..].try_into().ok()?);
                if horizontal == 0 || vertical == 0 {
                    return None;
                }
                aspect = Some((horizontal, vertical));
            }
            b"irot" if rotation.is_none() && matches!(data, [0..=3]) => rotation = Some(data[0]),
            b"imir" if mirror.is_none() && matches!(data, [0..=1]) => mirror = Some(data[0]),
            b"ispe" | b"clap" | b"irot" | b"imir" | b"pasp" => return None,
            _ => (),
        }
    }
    let coded = size?;
    let (mut w, mut h) = coded;
    if w == 0 || h == 0 {
        return None;
    }
    if let Some(crop) = aperture {
        w = cropped(w, &crop[..8], &crop[16..24])?;
        h = cropped(h, &crop[8..16], &crop[24..])?;
    }
    let mut pixels = (w, h);
    // Fit square display pixels inside the aperture, never enlarge a side.
    if let Some((x, y)) = aspect {
        let scale = |n, a, b| {
            let scaled = (u64::from(n) * u64::from(a) + u64::from(b / 2)) / u64::from(b);
            u32::try_from(scaled.max(1)).ok()
        };
        if x < y {
            w = scale(w, x, y)?;
        } else {
            h = scale(h, y, x)?;
        }
    }
    // irot counts counter-clockwise quarter turns. Record the equivalent
    // EXIF orientation alongside the already oriented display dimensions.
    let turns = rotation.unwrap_or(0);
    if turns % 2 == 1 {
        std::mem::swap(&mut w, &mut h);
        pixels = (pixels.1, pixels.0);
    }
    // AVIF applies imir after rotation. Axis 0 swaps top and bottom, axis
    // 1 swaps left and right. Only identity is admissible for a derivative.
    let orientations = match mirror {
        None => [1, 8, 3, 6],
        Some(0) => [4, 5, 2, 7],
        Some(_) => [2, 7, 4, 5],
    };
    Some(Geometry {
        primary: u32::try_from(id).ok()?,
        coded,
        pixels,
        display: (w, h, orientations[usize::from(turns)]),
    })
}

// Clean aperture uses rational lengths and signed offsets relative to
// centre. Check both edges in exact arithmetic before accepting a crop.
fn cropped(full: u32, length: &[u8], offset: &[u8]) -> Option<u32> {
    let n = u32::from_be_bytes(length[..4].try_into().ok()?);
    let d = u32::from_be_bytes(length[4..].try_into().ok()?);
    let pixels = n.checked_div(d)?;
    if pixels == 0 || n % d != 0 || pixels > full {
        return None;
    }
    let shift = i128::from(i32::from_be_bytes(offset[..4].try_into().ok()?));
    let denom = i128::from(u32::from_be_bytes(offset[4..].try_into().ok()?));
    let margin = i128::from(full - pixels) * denom;
    let edge = margin + 2 * shift;
    (denom > 0 && edge >= 0 && edge <= 2 * margin && edge % (2 * denom) == 0).then_some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reject_invalid_apertures_and_missing_associations() -> io::Result<()> {
        let crop = include_bytes!("../../tests/fixtures/crop.avif");
        let locate = |tag: &[u8]| crop.windows(4).position(|w| w == tag).expect("fixture box");
        let clap = locate(b"clap");
        let ipma = locate(b"ipma");
        for (at, value) in [
            (clap + 11, 0),    // zero width denominator
            (clap + 23, 0xf7), // horizontal offset -9 moves the left edge off canvas
            (clap + 27, 0),    // zero offset denominator
            (ipma + 13, 2),    // only another item owns the properties
            (ipma + 14, 255),  // truncated association list
            (ipma + 18, 0xff), // property index out of bounds
        ] {
            let mut bytes = crop.to_vec();
            bytes[at] = value;
            assert_eq!(
                geometry(&mut Cursor::new(bytes), Check::Derivative)?,
                None,
                "byte {at}"
            );
        }
        Ok(())
    }

    #[test]
    fn wide_associations_ignore_other_items_and_essential_bit() {
        let mut indexes = None;
        let table = [
            1, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 2, 1, 0, 1, 0, 1, 0, 1, 2, 0x80, 2, 0, 129,
        ];
        assert_eq!(associations(&table, 65537, &mut indexes), Some(()));
        assert_eq!(indexes, Some(vec![2, 129]));
    }
}
