//! Synthetic YCbCr patches. No camera files or platform codecs required.
use heifer_hevc_enc::encoder::{EncoderConfig, Planes, encode_picture};
use heifer_isobmff::{
    boxes::{ColorInfo, HevcConfig},
    writer::{HeifWriter, ImageSpec},
};
use moxcms::ColorProfile;

fn patch(writer: &mut HeifWriter, [y, cb, cr]: [u8; 3], hidden: bool) -> u32 {
    let planes = Planes {
        y: &[y; 128 * 128],
        chroma: Some((&[cb; 64 * 64], &[cr; 64 * 64])),
    };
    let picture = encode_picture(
        128,
        128,
        planes,
        &EncoderConfig::default()
            .with_threads(1)
            .with_full_range(true)
            .with_colour((2, 2, 6)),
    )
    .expect("HEVC patch");
    let config = HevcConfig::new(
        picture.profile_idc,
        picture.level_idc,
        picture.chroma_format,
        8,
        picture.parameter_sets,
    );
    let mut spec = ImageSpec::new(128, 128, config, &picture.slices);
    spec.hidden = hidden;
    writer.add_image(&spec)
}

pub fn blue_grid() -> Vec<u8> {
    let mut writer = HeifWriter::new();
    let tiles: Vec<_> = (0..20)
        .map(|_| patch(&mut writer, [29, 255, 107], true))
        .collect();
    let grid = writer.add_grid(1, 20, 2500, 100, &tiles, None, None);
    writer.add_xmp(grid, b"PRIVATE");
    writer.finish()
}

pub fn still(grid: bool, icc: bool, transfer: u16) -> Vec<u8> {
    let mut writer = HeifWriter::new();
    let patch_id = patch(&mut writer, [122, 104, 170], grid);
    let primary = if grid {
        let blue = patch(&mut writer, [29, 255, 107], true);
        let colour = ColorInfo::Nclx {
            primaries: 12,
            transfer,
            matrix: 6,
            full_range: true,
        };
        writer.add_grid(1, 2, 210, 100, &[patch_id, blue], Some(&colour), None)
    } else {
        patch_id
    };
    writer.set_primary(primary);
    if icc {
        writer.add_icc_profile(
            primary,
            &ColorProfile::new_display_p3().encode().expect("P3"),
        );
    }
    writer.add_orientation(primary, 6);
    writer.finish()
}
