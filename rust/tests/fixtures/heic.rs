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

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("field"))
}

// Change the three-entry iloc from version 0 to 1. Move the grid
// description into idat, leaving the two real tile samples in mdat.
pub fn inline_grid(extra: &[u8]) -> Vec<u8> {
    let mut bytes = still(true, true, 13);
    let offset = |tag: &[u8]| {
        bytes
            .windows(tag.len())
            .position(|w| w == tag)
            .expect("fixture box")
    };
    let extra_size = u32::try_from(extra.len()).expect("small fixture");
    let meta = offset(b"meta") - 4;
    let iloc = offset(b"iloc") - 4;
    let mdat = offset(b"mdat") - 4;
    let sizes = [meta, iloc, mdat].map(|at| number(&bytes, at));
    let grid = bytes.split_off(bytes.len() - 8);
    for (at, size) in [
        (meta, sizes[0] + 22 + extra_size),
        (iloc, sizes[1] + 6),
        (mdat, sizes[2] - 8),
    ] {
        bytes[at..at + 4].copy_from_slice(&size.to_be_bytes());
    }
    let header = (16 + extra_size).to_be_bytes();
    let inline = header
        .into_iter()
        .chain(*b"idat")
        .chain(grid)
        .chain(extra.iter().copied());
    bytes.splice(mdat..mdat, inline);
    bytes[iloc + 8] = 1;
    for index in (0..3).rev() {
        let entry = iloc + 16 + index * 14;
        let start = if index == 2 {
            0
        } else {
            number(&bytes, entry + 6) + 22 + extra_size
        };
        bytes[entry + 6..entry + 10].copy_from_slice(&start.to_be_bytes());
        bytes.splice(entry + 2..entry + 2, [0, u8::from(index == 2)]);
    }
    bytes
}
