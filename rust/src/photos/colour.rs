//! Colour inputs for SDR display copies. Decoders supply straight, full-range
//! RGB samples and either an embedded profile or declared RGB colour space.
use std::{fs::File, io, os::unix::fs::FileExt};

use image::{DynamicImage, RgbaImage};
use moxcms::{
    CicpColorPrimaries, CicpProfile, ColorProfile, DataColorSpace, Layout, MatrixCoefficients,
    ParsingOptions, TransferCharacteristics, TransformOptions,
};
use serde::{Deserialize, Serialize};

pub(super) const MAX_PROFILE: usize = 4 * 1024 * 1024;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Colour {
    #[default]
    Normal,
    Icc8,
    Icc16,
    Srgb,
    DisplayP3,
    LinearSrgb,
    Unsupported,
}

impl Colour {
    // Even 8-bit PNG iCCP needs a new generation. Older decoders could
    // silently discard a malformed profile and cache unconverted pixels.
    #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde skip predicate")]
    pub(super) fn legacy(&self) -> bool {
        *self == Self::Normal
    }
}

// image exposes the decompressed ICC profile but not PNG cICP. Inspect only
// chunk headers before IDAT, without inflating a profile during discovery.
pub(super) fn png_colour(file: &File, size: u64) -> io::Result<Colour> {
    let mut head = [0; 25];
    if size < 33 {
        return Ok(Colour::Normal);
    }
    file.read_exact_at(&mut head, 0)?;
    if !head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(Colour::Normal);
    }
    let mut offset = 33;
    let mut declared = None;
    let mut icc = false;
    for _ in 0..super::metadata::MAX_CHUNKS {
        if offset + 12 > size {
            break;
        }
        let mut chunk = [0; 8];
        file.read_exact_at(&mut chunk, offset)?;
        let len = u32::from_be_bytes(chunk[..4].try_into().expect("chunk length"));
        match &chunk[4..] {
            b"IDAT" => {
                // cICP takes precedence in either chunk order. Explicit
                // sRGB only changes old output when it overrides iCCP.
                return Ok(match (declared, icc, head[24]) {
                    (Some(Colour::Srgb) | None, false, _) => Colour::Normal,
                    (Some(colour), _, _) => colour,
                    (None, true, 16) => Colour::Icc16,
                    (None, true, _) => Colour::Icc8,
                });
            }
            b"iCCP" if !icc => icc = true,
            b"cICP" if declared.is_none() => {
                if len != 4 || offset + 16 > size {
                    break;
                }
                let mut data = [0; 8];
                file.read_exact_at(&mut data, offset + 8)?;
                let mut crc = crc32fast::Hasher::new();
                crc.update(b"cICP");
                crc.update(&data[..4]);
                if data[4..] != crc.finalize().to_be_bytes() {
                    break;
                }
                declared = Some(match data[..4] {
                    [1, 13, 0, 1] => Colour::Srgb,
                    [12, 13, 0, 1] => Colour::DisplayP3,
                    [1, 8, 0, 1] => Colour::LinearSrgb,
                    _ => break,
                });
            }
            b"cICP" | b"iCCP" => break,
            _ => (),
        }
        offset += 12 + u64::from(len);
    }
    Ok(Colour::Unsupported)
}

pub(super) fn profile(icc: Option<&[u8]>, colour: Colour) -> io::Result<Option<ColorProfile>> {
    match (colour, icc) {
        (Colour::Unsupported, _) => Err(io::ErrorKind::Unsupported.into()),
        (Colour::Srgb, _) | (Colour::Normal, None) => Ok(None),
        (Colour::Icc8 | Colour::Icc16, None) => Err(io::ErrorKind::InvalidData.into()),
        (Colour::Normal | Colour::Icc8 | Colour::Icc16, Some(icc)) => {
            let options = ParsingOptions {
                max_profile_size: MAX_PROFILE,
                max_allowed_clut_size: 4 * 1024 * 1024,
                ..ParsingOptions::default()
            };
            let profile = ColorProfile::new_from_slice_with_options(icc, options)
                .map_err(io::Error::other)?;
            if profile.color_space != DataColorSpace::Rgb {
                return Err(io::ErrorKind::Unsupported.into());
            }
            Ok(Some(profile))
        }
        (Colour::DisplayP3, _) => Ok(Some(ColorProfile::new_display_p3())),
        (Colour::LinearSrgb, _) => Ok(Some(ColorProfile::new_from_cicp(CicpProfile {
            color_primaries: CicpColorPrimaries::Bt709,
            transfer_characteristics: TransferCharacteristics::Linear,
            matrix_coefficients: MatrixCoefficients::Identity,
            full_range: true,
        }))),
    }
}

pub(super) fn to_srgb(
    mut image: DynamicImage,
    profile: Option<&ColorProfile>,
) -> io::Result<RgbaImage> {
    let Some(profile) = profile else {
        return Ok(image.into_rgba8());
    };
    let srgb = ColorProfile::new_srgb();
    // Work on the decoder's allocation. In particular, don't expand RGB16
    // to a second full-size RGBA16 plane just to supply opaque alpha.
    let (layout, samples) = match &mut image {
        DynamicImage::ImageRgb16(rgb) => (Layout::Rgb, rgb.as_mut()),
        DynamicImage::ImageRgba16(rgba) => (Layout::Rgba, rgba.as_mut()),
        DynamicImage::ImageRgb8(_)
        | DynamicImage::ImageRgba8(_)
        | DynamicImage::ImageLuma8(_)
        | DynamicImage::ImageLumaA8(_) => {
            let mut rgba = image.into_rgba8();
            let transform = profile
                .create_in_place_transform_8bit(Layout::Rgba, &srgb, TransformOptions::default())
                .map_err(io::Error::other)?;
            for block in rgba.as_mut().chunks_mut(4096 * 4) {
                transform.transform(block).map_err(io::Error::other)?;
            }
            return Ok(rgba);
        }
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    let transform = profile
        .create_in_place_transform_16bit(
            layout,
            &srgb,
            TransformOptions {
                prefer_fixed_point: false,
                ..TransformOptions::default()
            },
        )
        .map_err(io::Error::other)?;
    for block in samples.chunks_mut(4096 * layout.channels()) {
        transform.transform(block).map_err(io::Error::other)?;
    }
    Ok(image.into_rgba8())
}
