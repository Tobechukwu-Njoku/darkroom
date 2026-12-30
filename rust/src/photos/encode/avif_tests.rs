use super::*;
use crate::photos::heif::{Check, Codec, decode, geometry};
use heifer::{CleanAperture, HeifFile, MetadataPatch, TransformAction::Set};
use heifer_isobmff::{
    boxes::ColorInfo,
    writer::{Av1ImageSpec, HeifWriter},
};
use image::Rgba;
use moxcms::ColorProfile;

const WIDE: &[u8] = include_bytes!("../../../tests/fixtures/wide.avif");
const CROP: &[u8] = include_bytes!("../../../tests/fixtures/crop.avif");

fn pixels(bytes: &[u8]) -> io::Result<RgbaImage> {
    let layout = geometry(&mut Cursor::new(bytes), Check::Header)?.expect("layout");
    decode(Codec::Av1, bytes, layout.display, 10000, 1024 * 1024)
}

#[test]
fn avif_geometry_and_alpha_are_applied_once() -> io::Result<()> {
    let source = RgbaImage::from_fn(48, 16, |x, _| {
        Rgba(match x {
            0..16 => [255, 0, 0, 255],
            16..32 => [0, 255, 0, 96],
            _ => [0, 0, 255, 192],
        })
    });
    let bytes = encode(&source, "avif")?;
    let crop = MetadataPatch::new().with_clean_aperture(Set(CleanAperture {
        width: (32, 1),
        height: (16, 1),
        horiz_offset: (8, 1),
        vert_offset: (0, 1),
    }));
    let cropped = heifer::remux_metadata(&bytes, &crop).map_err(io::Error::other)?;
    let patch = MetadataPatch::new()
        .with_rotation(Set(1))
        .with_mirror(Set(true));
    let turned = heifer::remux_metadata(&cropped, &patch).map_err(io::Error::other)?;
    let image = pixels(&turned)?;
    assert_eq!(image.dimensions(), (16, 32));
    let top = image.get_pixel(8, 8);
    let bottom = image.get_pixel(8, 24);
    assert!(top[1] > 240 && top[3].abs_diff(96) <= 2, "{top:?}");
    assert!(
        bottom[2] > 240 && bottom[3].abs_diff(192) <= 2,
        "{bottom:?}"
    );
    assert_eq!(pixels(CROP)?.dimensions(), (16, 16));
    assert_eq!(
        pixels(include_bytes!("../../../tests/fixtures/turn.avif"))?.dimensions(),
        (16, 32)
    );
    Ok(())
}

// Rewrap real AV1 data with a different first item and explicit colour
// signals. Reuse the coded bytes so differences come only from the tags.
fn tagged(bytes: &[u8], transfer: u16, icc: Option<&[u8]>) -> Vec<u8> {
    let mut writer = HeifWriter::new();
    for (data, primary) in [(WIDE, false), (bytes, true)] {
        let file = HeifFile::parse(data).expect("fixture");
        let id = file.primary_id;
        let config = file.av1_config(id).expect("config").expect("AV1");
        let frame = file.item_data(id).expect("frame");
        let mut spec = Av1ImageSpec::new(32, 16, config, &frame);
        if primary {
            spec.color = Some(ColorInfo::Nclx {
                primaries: 1,
                transfer,
                matrix: 2,
                full_range: true,
            });
        }
        let item = writer.add_av1_image(&spec);
        if primary {
            writer.set_primary(item);
            if let Some(data) = icc {
                writer.add_icc_profile(item, data);
            }
        }
    }
    writer.finish()
}

#[test]
fn avif_primary_uses_icc_then_nclx_and_rejects_hdr() -> io::Result<()> {
    let source = RgbaImage::from_pixel(32, 16, Rgba([128, 128, 128, 255]));
    let bytes = encode(&source, "avif")?;
    let srgb = ColorProfile::new_srgb().encode().expect("ICC");
    for (icc, expected) in [(None, 188), (Some(srgb.as_slice()), 128)] {
        let encoded = tagged(&bytes, 8, icc);
        let image = pixels(&encoded)?;
        let middle = image.get_pixel(16, 8);
        assert!(middle[0].abs_diff(expected) <= 2, "{middle:?}");
    }
    for signal in [16, 18, 255] {
        assert_eq!(
            pixels(&tagged(&bytes, signal, None))
                .expect_err("unsupported")
                .kind(),
            io::ErrorKind::Unsupported
        );
    }
    assert!(pixels(&tagged(&bytes, 13, Some(&[0; 128]))).is_err());
    Ok(())
}

#[test]
fn avif_linear_shadow_keeps_ten_bit_precision() -> io::Result<()> {
    // In linear light 2/1023 maps to sRGB code 6. Rounding to 8 bits
    // before conversion would give either 0 or 13.
    let bytes = ravif::Encoder::new()
        .with_num_threads(Some(1))
        .with_quality(100.)
        .encode_raw_planes_10_bit(
            32,
            16,
            [[2; 3]; 512],
            None::<[u16; 0]>,
            ravif::PixelRange::Full,
            ravif::MatrixCoefficients::Identity,
        )
        .map_err(io::Error::other)?
        .avif_file;
    let image = pixels(&tagged(&bytes, 8, None))?;
    let pixel = image.get_pixel(16, 8);
    assert!(pixel[0].abs_diff(6) <= 2, "{pixel:?}");
    Ok(())
}

#[test]
fn avif_pixel_aspect_changes_the_target_without_recropping() -> io::Result<()> {
    // Replace the fixture's optional 16-byte pixi with a 1:2 pasp.
    let mut bytes = WIDE.to_vec();
    let index = bytes.windows(4).position(|s| s == b"pixi").expect("pixi");
    bytes[index..index + 12].copy_from_slice(b"pasp\0\0\0\x01\0\0\0\x02");
    let layout = geometry(&mut Cursor::new(&bytes), Check::Header)?.expect("geometry");
    assert_eq!(layout.display, (16, 16, 1));
    assert!(!layout.matches_derivative((32, 16)));
    assert_eq!(pixels(&bytes)?.dimensions(), (32, 16));
    bytes[index + 11] = 0;
    assert!(geometry(&mut Cursor::new(&bytes), Check::Header)?.is_none());
    Ok(())
}

#[test]
fn avif_limits_cover_coded_pixels_and_reject_invalid_frames() {
    for (count, budget) in [(256, 4096), (512, 4095)] {
        assert_eq!(
            decode(Codec::Av1, CROP, (16, 16, 1), count, budget)
                .expect_err("limit")
                .kind(),
            io::ErrorKind::FileTooLarge
        );
    }
    let locate = |tag: &[u8]| WIDE.windows(4).position(|s| s == tag).expect("box");
    let mut wrong = WIDE.to_vec();
    wrong[locate(b"ispe") + 11] = 16;
    assert!(pixels(&wrong).is_err());
    let mut motion = WIDE.to_vec();
    motion[8..12].copy_from_slice(b"avis");
    assert!(pixels(&motion).is_err());
    let mut corrupt = WIDE.to_vec();
    corrupt[locate(b"mdat") + 4..].fill(0);
    assert!(pixels(&corrupt).is_err());
    assert!(decode(Codec::Av1, WIDE, (32, 16, 3), 512, 4096).is_err());
}
