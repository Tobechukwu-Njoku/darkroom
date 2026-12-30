//! One still picture or a single grid of independent HEVC pictures.
//! Inspect the same parameter sets the decoder will use before it allocates
//! its workspace. Neither ispe nor a grid's output bounds the coded frame.
use std::io::{self, ErrorKind};

use heifer::{HeifFile, ItemId};
use heifer_hevc_dec::{
    decoder::parse_base_parameter_sets,
    nal::{NalHeader, NalUnitType},
};
use heifer_isobmff::boxes::Property;
use moxcms::ColorProfile;

use super::{Geometry, input};

const MAX_TILES: usize = 1024;
const MAX_UNITS: usize = 256;

fn unit(bytes: &[u8]) -> io::Result<NalUnitType> {
    let header = NalHeader::parse(bytes).map_err(io::Error::other)?;
    if header.layer_id != 0 || header.temporal_id != 0 {
        return Err(ErrorKind::Unsupported.into());
    }
    Ok(header.unit_type)
}

// Do this in a single pass before the decoder collects a vector of slices.
// No in-band parameter sets, second picture or inter-picture dependencies.
fn picture(mut data: &[u8], prefix: usize) -> io::Result<()> {
    let mut started = false;
    for _ in 0..MAX_UNITS {
        if data.is_empty() {
            break;
        }
        let length = data
            .split_off(..prefix)
            .ok_or(ErrorKind::InvalidData)?
            .iter()
            .fold(0usize, |n, &b| (n << 8) | usize::from(b));
        let nal = data.split_off(..length).ok_or(ErrorKind::InvalidData)?;
        match unit(nal)? {
            NalUnitType::IrapSlice(_) => {
                let first = nal.get(2).ok_or(ErrorKind::InvalidData)? & 0x80 != 0;
                if first == started {
                    return Err(ErrorKind::InvalidData.into());
                }
                started = true;
            }
            NalUnitType::PrefixSei | NalUnitType::SuffixSei | NalUnitType::AccessUnitDelimiter => {}
            _ => return Err(ErrorKind::Unsupported.into()),
        }
    }
    if !data.is_empty() {
        return Err(ErrorKind::FileTooLarge.into());
    }
    if !started {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Frame {
    size: (u32, u32),
    pixels: u64,
    depth: u8,
    colour: (u8, u8, u8),
}

fn frame(file: &HeifFile<'_>, id: ItemId, tile: bool) -> io::Result<Frame> {
    if file.item(id).map_err(io::Error::other)?.item_type.0 != *b"hvc1"
        || !file.referenced_items(id, b"dimg").is_empty()
        || !file.referenced_items(id, b"pred").is_empty()
        || (tile && !file.auxiliary_items(id).is_empty())
    {
        return Err(ErrorKind::Unsupported.into());
    }
    input::transforms(file, id, tile)?;
    let config = file
        .hevc_config(id)
        .map_err(io::Error::other)?
        .ok_or(ErrorKind::InvalidData)?;
    if config.nal_units.len() > MAX_UNITS || !matches!(config.nal_length_size, 1 | 2 | 4) {
        return Err(ErrorKind::InvalidData.into());
    }
    for nal in &config.nal_units {
        if !matches!(
            unit(nal)?,
            NalUnitType::Vps
                | NalUnitType::Sps
                | NalUnitType::Pps
                | NalUnitType::PrefixSei
                | NalUnitType::SuffixSei
        ) {
            return Err(ErrorKind::Unsupported.into());
        }
    }
    let sets = parse_base_parameter_sets(&config.nal_units).map_err(io::Error::other)?;
    let mut sequences = sets.sps.iter().flatten();
    let sps = sequences.next().ok_or(ErrorKind::InvalidData)?;
    let size = sps.output_size();
    if sequences.next().is_some()
        || !matches!(sps.bit_depth_luma, 8 | 10)
        || sps.vui.as_ref().is_some_and(|v| v.field_seq_flag)
        || file.image_size(id).map_err(io::Error::other)? != Some(size)
        || size.0 == 0
        || size.1 == 0
    {
        return Err(ErrorKind::Unsupported.into());
    }
    let pixels =
        u64::from(sps.pic_width_in_luma_samples) * u64::from(sps.pic_height_in_luma_samples);
    // Codec scratch is additional to heifer's RGBA budget. Bound the
    // actual, pre-conformance-window picture independently of the canvas.
    if pixels > if tile { 4_194_304 } else { 26_000_000 } {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let colour = sps.vui.as_ref().map_or((2, 2, 2), |v| {
        (
            v.colour_primaries,
            v.transfer_characteristics,
            v.matrix_coeffs,
        )
    });
    if matches!(colour.1, 16 | 18) || !matches!(colour.2, 0..=2 | 4..=9) {
        return Err(ErrorKind::Unsupported.into());
    }
    let data = file.item_data(id).map_err(io::Error::other)?;
    picture(&data, usize::from(config.nal_length_size))?;
    Ok(Frame {
        size,
        pixels,
        depth: sps.bit_depth_luma,
        colour,
    })
}

fn colours<'a>(file: &'a HeifFile<'_>, id: ItemId) -> io::Result<Vec<&'a Property>> {
    Ok(file
        .item_properties(id)
        .map_err(io::Error::other)?
        .filter(|p| {
            matches!(p, Property::Color(_))
                || matches!(p, Property::Unknown(tag, _) if &tag.0 == b"colr")
        })
        .collect())
}

pub(super) fn check(
    file: &HeifFile<'_>,
    layout: &Geometry,
    max_pixels: u64,
    max_bytes: u64,
) -> io::Result<(Option<ColorProfile>, u64)> {
    let id = file.primary_id;
    // Ignore depth and gain maps, but never drop transparency or cause an
    // uninspected auxiliary image to be decoded as a second plane.
    for aux in file.auxiliary_items(id) {
        if file.item_properties(aux).map_err(io::Error::other)?.any(|p| matches!(
            p, Property::AuxiliaryType(t) if matches!(t.as_str(), "urn:mpeg:hevc:2015:auxid:1" | "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha")
        )) {
            return Err(ErrorKind::Unsupported.into());
        }
    }
    if !file.referenced_items(id, b"prem").is_empty()
        || !file.referenced_items(id, b"pred").is_empty()
    {
        return Err(ErrorKind::Unsupported.into());
    }
    let is_grid = file.primary_item().map_err(io::Error::other)?.item_type.0 == *b"grid";
    let single = [id];
    let mut canvas = 0;
    let mut shape = (1, 1);
    let tiles = if is_grid {
        input::transforms(file, id, false)?;
        if !matches!(file.stored_size(id).map_err(io::Error::other)?, 8 | 12) {
            return Err(ErrorKind::InvalidData.into());
        }
        let grid = file.grid(id).map_err(io::Error::other)?;
        let tiles = file.referenced_items(id, b"dimg");
        if tiles.len() > MAX_TILES {
            return Err(ErrorKind::FileTooLarge.into());
        }
        if tiles.len() != usize::from(grid.columns) * usize::from(grid.rows)
            || (grid.output_width, grid.output_height) != layout.coded
        {
            return Err(ErrorKind::InvalidData.into());
        }
        shape = (u32::from(grid.columns), u32::from(grid.rows));
        canvas = u64::from(grid.output_width) * u64::from(grid.output_height);
        tiles
    } else {
        &single
    };
    let first = *tiles.first().ok_or(ErrorKind::InvalidData)?;
    let mut remaining = file.file_size();
    let mut reference = None;
    let tags = colours(file, first)?;
    for &tile in tiles {
        remaining = remaining
            .checked_sub(file.stored_size(tile).map_err(io::Error::other)?)
            .ok_or(ErrorKind::FileTooLarge)?;
        let current = frame(file, tile, is_grid)?;
        if current.pixels > max_pixels || current.pixels + canvas > max_bytes / 8 {
            return Err(ErrorKind::FileTooLarge.into());
        }
        if reference.as_ref().is_some_and(|f| *f != current) || colours(file, tile)? != tags {
            return Err(ErrorKind::Unsupported.into());
        }
        reference = Some(current);
    }
    let frame = reference.ok_or(ErrorKind::InvalidData)?;
    let (w, h) = layout.coded;
    if (w.div_ceil(frame.size.0), h.div_ceil(frame.size.1)) != shape
        || (!is_grid && frame.size != layout.coded)
    {
        return Err(ErrorKind::InvalidData.into());
    }
    let primary = colours(file, id)?;
    if !tags.is_empty() && !primary.is_empty() && primary != tags {
        return Err(ErrorKind::Unsupported.into());
    }
    let owner = if primary.is_empty() { first } else { id };
    Ok((input::profile(file, owner, frame.colour)?, frame.pixels))
}
