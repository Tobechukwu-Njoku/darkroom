//! Check the self-contained, file-relative AVIF layout used for cache
//! derivatives. An ispe property alone says nothing about payload availability.
use std::{fs::File, io, ops::Range, os::unix::fs::FileExt};

const MAX_META: u64 = 4 * 1024 * 1024;

pub(super) fn has_payload(file: &File, size: u64) -> io::Result<bool> {
    let mut offset = 0;
    let mut metadata = None;
    let mut media = None;
    // Skip media by offset. Never allocate or loop according to the file size.
    for _ in 0..1024 {
        if offset == size {
            break;
        }
        if size - offset < 8 {
            return Ok(false);
        }
        let mut header = [0; 8];
        file.read_exact_at(&mut header, offset)?;
        let mut length = u64::from(u32::from_be_bytes(
            header[..4].try_into().expect("box size"),
        ));
        let mut start = offset + 8;
        match length {
            0 => length = size - offset,
            1 => {
                let mut large = [0; 8];
                file.read_exact_at(&mut large, start)?;
                length = u64::from_be_bytes(large);
                start += 8;
            }
            _ => (),
        }
        if length < start - offset || length > size - offset {
            return Ok(false);
        }
        offset += length;
        match &header[4..] {
            b"meta" if metadata.is_none() && offset - start <= MAX_META => {
                let mut data = vec![0; usize::try_from(offset - start).expect("bounded metadata")];
                file.read_exact_at(&mut data, start)?;
                metadata = Some(data);
            }
            b"mdat" if media.is_none() => media = Some(start..offset),
            b"meta" | b"mdat" => return Ok(false),
            _ => (),
        }
    }
    Ok(match (metadata, media) {
        (Some(meta), Some(range)) if offset == size => primary(&meta, &range).is_some(),
        _ => false,
    })
}

fn number(data: &mut &[u8], width: usize) -> Option<u64> {
    let bytes = data.split_off(..width)?;
    Some(bytes.iter().fold(0, |n, &b| (n << 8) | u64::from(b)))
}

fn primary(mut meta: &[u8], media: &Range<u64>) -> Option<()> {
    meta.split_off(..4)?; // FullBox version and flags
    let mut id = None;
    let mut locations = None;
    while !meta.is_empty() {
        let len = usize::try_from(number(&mut meta, 4)?).ok()?;
        let tag = meta.split_off(..4)?;
        let mut data = meta.split_off(..len.checked_sub(8)?)?;
        match tag {
            b"pitm" if id.is_none() => {
                let size = match data.split_off(..4)?[0] {
                    0 => 2,
                    1 => 4,
                    _ => return None,
                };
                id = Some(number(&mut data, size)?);
            }
            b"iloc" if locations.is_none() => locations = Some(data),
            b"pitm" | b"iloc" => return None,
            _ => (),
        }
    }
    let mut data = locations?;
    let id = id?;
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
        if !selected {
            data.split_off(
                ..usize::try_from(extents)
                    .ok()?
                    .checked_mul(index + offset + length)?,
            )?;
            continue;
        }
        if found || construction != 0 || reference != 0 || extents == 0 {
            return None;
        }
        found = true;
        for _ in 0..extents {
            data.split_off(..index)?;
            let begin = start.checked_add(number(&mut data, offset)?)?;
            let bytes = number(&mut data, length)?;
            if bytes == 0 || begin < media.start || begin.checked_add(bytes)? > media.end {
                return None;
            }
        }
    }
    (found && data.is_empty()).then_some(())
}
