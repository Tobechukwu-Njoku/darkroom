//! Still AV1 and HEVC items. Keep container inspection separate from pixel work
//! so discovery never starts a decoder or follows a thumbnail reference.
use std::io::{self, Cursor, ErrorKind};

use heifer::{HeifFile, ItemId, Options};
use heifer_av1_dec::{ColorConfig, ObuType};
use heifer_isobmff::boxes::{ColorInfo, Property};
use image::{DynamicImage, ImageBuffer, RgbaImage};
use moxcms::{
    CicpColorPrimaries, CicpProfile, ColorProfile, MatrixCoefficients, TransferCharacteristics,
};

use super::{Check, Codec, Geometry, geometry, hevc};
use crate::photos::{colour, metadata::Dimensions};

pub(in crate::photos) fn parse(bytes: &[u8]) -> io::Result<(HeifFile<'_>, Geometry, Codec)> {
    let layout = geometry(&mut Cursor::new(bytes), Check::Input)?.ok_or(ErrorKind::InvalidData)?;
    let file = HeifFile::parse(bytes).map_err(io::Error::other)?;
    let brand = |tag| file.file_type.has_brand(tag);
    if file.primary_id != layout.primary || brand(b"avis") {
        return Err(ErrorKind::Unsupported.into());
    }
    let codec = match &file.primary_item().map_err(io::Error::other)?.item_type.0 {
        b"av01" if brand(b"avif") => Codec::Av1,
        b"hvc1" | b"grid"
            if !brand(b"avif")
                && !brand(b"msf1")
                && !brand(b"hevc")
                && !brand(b"hevx")
                && (brand(b"heic") || brand(b"heix") || brand(b"mif1")) =>
        {
            Codec::Hevc
        }
        _ => return Err(ErrorKind::Unsupported.into()),
    };
    Ok((file, layout, codec))
}

pub(super) fn transforms(file: &HeifFile<'_>, id: ItemId, tile: bool) -> io::Result<()> {
    let item = file.item(id).map_err(io::Error::other)?;
    // ipma gives the operation order. Only accept the order used by the
    // geometry probe, even when a different order would give the same size.
    let mut last = 0;
    let associations = item.properties.iter().filter(|a| a.index != 0);
    for (property, association) in file
        .item_properties(id)
        .map_err(io::Error::other)?
        .zip(associations)
    {
        let step = match property {
            Property::CleanAperture { .. } => 1,
            Property::Rotation(_) => 2,
            Property::Mirror(_) => 3,
            Property::Unknown(tag, _)
                if association.essential && !matches!(&tag.0, b"av1C" | b"pasp") =>
            {
                return Err(ErrorKind::Unsupported.into());
            }
            _ => continue,
        };
        if tile || step <= last {
            return Err(ErrorKind::InvalidData.into());
        }
        last = step;
    }
    Ok(())
}

// Inspect the actual frame before allocating pixels. ispe can disagree
// with the bitstream, and a tiny aperture can hide a very large canvas.
fn frame(file: &HeifFile<'_>, id: ItemId, coded: (u32, u32)) -> io::Result<ColorConfig> {
    let item = file.item(id).map_err(io::Error::other)?;
    if item.item_type.0 != *b"av01"
        || file.image_size(id).map_err(io::Error::other)? != Some(coded)
        || !file.referenced_items(id, b"dimg").is_empty()
        || !file.referenced_items(id, b"pred").is_empty()
        || file.stored_size(id).map_err(io::Error::other)? > file.file_size()
    {
        return Err(ErrorKind::InvalidData.into());
    }
    transforms(file, id, false)?;
    let config = file
        .av1_config(id)
        .map_err(io::Error::other)?
        .ok_or(ErrorKind::InvalidData)?;
    let data = file.item_data(id).map_err(io::Error::other)?;
    // The frame parser collects a vector. Reject layered inputs before
    // letting a long stream of short headers expand into that vector.
    let mut seen = false;
    for (i, obu) in heifer_av1_dec::obus(&data).enumerate() {
        if i >= 4096 {
            return Err(ErrorKind::FileTooLarge.into());
        }
        match obu.map_err(io::Error::other)?.obu_type {
            ObuType::FrameHeader | ObuType::Frame if !seen => seen = true,
            ObuType::FrameHeader | ObuType::Frame | ObuType::RedundantFrameHeader => {
                return Err(ErrorKind::Unsupported.into());
            }
            _ => (),
        }
    }
    let frames = heifer_av1_dec::frames(&data, &config.config_obus).map_err(io::Error::other)?;
    let [frame] = frames.as_slice() else {
        return Err(ErrorKind::InvalidData.into());
    };
    let header = &frame.header;
    if !header.show_frame
        || header.show_existing_frame.is_some()
        || (header.upscaled_width, header.frame_height) != coded
    {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(frame.sequence.color)
}

// Heifer handles the YUV matrix and range, unpremultiplies alpha and
// applies clap/irot/imir. Ask for coded RGB, never its tone-mapped sRGB.
pub(super) fn profile(
    file: &HeifFile<'_>,
    id: ItemId,
    stream: (u8, u8, u8),
) -> io::Result<Option<ColorProfile>> {
    let mut icc = None;
    let mut nclx = None;
    for property in file.item_properties(id).map_err(io::Error::other)? {
        match property {
            Property::Color(ColorInfo::Icc(data)) if icc.is_none() => icc = Some(data.as_slice()),
            Property::Color(ColorInfo::Nclx {
                primaries,
                transfer,
                matrix,
                ..
            }) if nclx.is_none() => {
                nclx = Some((*primaries, *transfer, *matrix));
            }
            Property::Color(_) => return Err(ErrorKind::InvalidData.into()),
            Property::Unknown(tag, _) if &tag.0 == b"colr" => {
                return Err(ErrorKind::Unsupported.into());
            }
            _ => (),
        }
    }
    // Unspecified values inherit the bitstream declaration. Without a
    // declaration, use the usual sRGB primaries and transfer.
    let (p, t, m) = nclx.unwrap_or((2, 2, 2));
    let resolve = |outer, inner| if outer == 2 { u16::from(inner) } else { outer };
    let matrix = resolve(m, stream.2);
    let transfer = resolve(t, stream.1);
    if !matches!(matrix, 0..=2 | 4..=9) || matches!(transfer, 16 | 18) {
        return Err(ErrorKind::Unsupported.into());
    }
    // Use the actual associated ICC property. A convenience lookup can
    // silently discard an empty or unsupported profile.
    if icc.is_some() {
        return colour::profile(icc, colour::Colour::Normal);
    }
    let color_primaries = match resolve(p, stream.0) {
        1 | 2 => CicpColorPrimaries::Bt709,
        9 => CicpColorPrimaries::Bt2020,
        12 => CicpColorPrimaries::Smpte432,
        _ => return Err(ErrorKind::Unsupported.into()),
    };
    let transfer_characteristics = match transfer {
        1 | 6 | 14 | 15 => TransferCharacteristics::Bt709,
        2 | 13 if color_primaries == CicpColorPrimaries::Bt709 => return Ok(None),
        2 | 13 => TransferCharacteristics::Srgb,
        8 => TransferCharacteristics::Linear,
        _ => return Err(ErrorKind::Unsupported.into()),
    };
    Ok(Some(ColorProfile::new_from_cicp(CicpProfile {
        color_primaries,
        transfer_characteristics,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    })))
}

fn av1(file: &HeifFile<'_>, layout: &Geometry) -> io::Result<(Option<ColorProfile>, bool)> {
    let id = file.primary_id;
    let stream = frame(file, id, layout.coded)?;
    let profile = profile(
        file,
        id,
        (
            stream.color_primaries,
            stream.transfer_characteristics,
            stream.matrix_coefficients,
        ),
    )?;
    let auxiliaries = file.auxiliary_items(id);
    let premultiplied = file.referenced_items(id, b"prem");
    if !premultiplied.is_empty() && premultiplied != auxiliaries {
        return Err(ErrorKind::InvalidData.into());
    }
    match auxiliaries.as_slice() {
        [] => (),
        &[alpha] => {
            if alpha == id
                || !file.auxiliary_items(alpha).is_empty()
                || !frame(file, alpha, layout.coded)?.monochrome
            {
                return Err(ErrorKind::InvalidData.into());
            }
        }
        _ => return Err(ErrorKind::Unsupported.into()),
    }
    Ok((profile, !auxiliaries.is_empty()))
}

pub(in crate::photos) fn decode(
    codec: Codec,
    bytes: &[u8],
    expected: Dimensions,
    max_pixels: u64,
    max_bytes: u64,
) -> io::Result<RgbaImage> {
    let (file, layout, actual) = parse(bytes)?;
    if codec != actual {
        return Err(ErrorKind::Unsupported.into());
    }
    if layout.display != expected {
        return Err(ErrorKind::InvalidData.into());
    }
    let pixels = u64::from(layout.coded.0) * u64::from(layout.coded.1);
    if pixels > max_pixels || pixels > max_bytes / 8 {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let id = file.primary_id;
    let (profile, alpha, limit) = match codec {
        Codec::Av1 => {
            let (profile, alpha) = av1(&file, &layout)?;
            (profile, alpha, pixels)
        }
        Codec::Hevc => {
            let (profile, largest) = hevc::check(&file, &layout, max_pixels, max_bytes)?;
            (profile, false, largest.max(pixels))
        }
    };
    let options = Options::new()
        .with_max_threads(1)
        .with_max_pixels(limit)
        .with_max_memory_bytes(max_bytes);
    let mut image = heifer::decode_item(&file, id, &options).map_err(|error| match error {
        heifer::Error::LimitExceeded(_) => io::Error::from(ErrorKind::FileTooLarge),
        heifer::Error::Unsupported(_) => ErrorKind::Unsupported.into(),
        _ => ErrorKind::InvalidData.into(),
    })?;
    if (image.width, image.height) != layout.pixels || image.has_alpha != alpha {
        return Err(ErrorKind::InvalidData.into());
    }
    if profile.is_none() {
        return RgbaImage::from_raw(image.width, image.height, image.to_rgba8())
            .ok_or_else(|| ErrorKind::InvalidData.into());
    }
    // The u16 plane holds native 8/10/12-bit codes, including alpha.
    // Expand in place before moxcms so conversion precedes quantisation.
    let max = u32::from(image.max_value());
    for sample in &mut image.data {
        *sample = u16::try_from((u32::from(*sample) * 65535 + max / 2) / max)
            .map_err(|_| ErrorKind::InvalidData)?;
    }
    let rgba = ImageBuffer::from_raw(image.width, image.height, image.data)
        .ok_or(ErrorKind::InvalidData)?;
    colour::to_srgb(DynamicImage::ImageRgba16(rgba), profile.as_ref())
}
