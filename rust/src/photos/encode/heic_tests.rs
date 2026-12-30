use std::{
    fs,
    io::{self, Cursor, ErrorKind},
};

use crate::photos::{
    check_metadata, check_quality,
    heif::{self, Check, Codec},
    metadata,
};

#[path = "../../../tests/fixtures/heic.rs"]
mod fixture;
pub(super) use fixture::blue_grid;

fn pixels(bytes: &[u8]) -> io::Result<image::RgbaImage> {
    let layout = heif::geometry(&mut Cursor::new(bytes), Check::Header)?.expect("layout");
    heif::decode(Codec::Hevc, bytes, layout.display, 100_000, 1024 * 1024)
}

#[test]
fn heic_single_and_rotated_grid_convert_display_p3_once() -> io::Result<()> {
    for (grid, icc) in [(false, true), (true, false), (true, true)] {
        let bytes = fixture::still(grid, icc, 13);
        let image = pixels(&bytes)?;
        assert_eq!(
            image.dimensions(),
            if grid { (100, 210) } else { (128, 128) }
        );
        // Full-range BT.601 YCbCr (122,104,170) gives P3 (181,100,79).
        // Applying the linear P3-to-sRGB matrix increases red to about 193.
        let patch = image.get_pixel(32, 32);
        for (actual, expected) in patch.0.into_iter().zip([193, 95, 73, 255]) {
            assert!(actual.abs_diff(expected) <= 4, "{patch:?}");
        }
        if grid {
            let blue = image.get_pixel(32, 180);
            assert!(blue[0] < 10 && blue[2] > 245, "{blue:?}");
        }
    }
    Ok(())
}

#[test]
fn heic_ten_bit_grid_preserves_row_order_and_ignores_depth() -> io::Result<()> {
    use heifer_hevc_enc::encoder::{EncoderConfig, Planes16, encode_picture16};
    use heifer_isobmff::{
        boxes::HevcConfig,
        writer::{HeifWriter, ImageSpec},
    };

    let mut writer = HeifWriter::new();
    let mut tiles = Vec::new();
    for y in [128, 256, 512, 768, 0] {
        let neutral = [512; 32 * 32];
        let picture = encode_picture16(
            64,
            64,
            Planes16 {
                bit_depth: 10,
                y: &[y; 64 * 64],
                chroma: Some((&neutral, &neutral)),
            },
            &EncoderConfig::default()
                .with_full_range(true)
                .with_colour((1, 13, 6))
                .with_threads(1),
        )
        .expect("Main 10");
        let config = HevcConfig::new(
            picture.profile_idc,
            picture.level_idc,
            picture.chroma_format,
            10,
            picture.parameter_sets,
        );
        let mut spec = ImageSpec::new(64, 64, config, &picture.slices);
        spec.hidden = true;
        if y == 0 {
            spec.auxiliary_type = Some("urn:mpeg:hevc:2015:auxid:2");
        }
        tiles.push(writer.add_image(&spec));
    }
    let grid = writer.add_grid(2, 2, 120, 96, &tiles[..4], None, None);
    writer.add_reference(*b"auxl", tiles[4], &[grid]);
    let bytes = writer.finish();
    let image = pixels(&bytes)?;
    assert_eq!(image.dimensions(), (120, 96));
    for (x, y, value) in [(32, 32, 32), (90, 32, 64), (32, 80, 128), (90, 80, 192)] {
        let pixel = image.get_pixel(x, y);
        assert!(pixel[0].abs_diff(value) <= 2, "{pixel:?}");
    }
    let mut alpha = bytes;
    let at = offset(&alpha, b"auxid:2");
    alpha[at + 6] = b'1';
    assert!(pixels(&alpha).is_err());
    Ok(())
}

fn offset(bytes: &[u8], tag: &[u8]) -> usize {
    bytes
        .windows(tag.len())
        .position(|w| w == tag)
        .expect("box")
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("field"))
}

// Change the three-entry iloc from version 0 to 1. Move the grid
// description into idat, leaving the two real tile samples in mdat.
fn inline_grid(mut bytes: Vec<u8>) -> Vec<u8> {
    let meta = offset(&bytes, b"meta") - 4;
    let iloc = offset(&bytes, b"iloc") - 4;
    let mdat = offset(&bytes, b"mdat") - 4;
    let sizes = [meta, iloc, mdat].map(|at| number(&bytes, at));
    let grid = bytes.split_off(bytes.len() - 8);
    for (at, size) in [
        (meta, sizes[0] + 22),
        (iloc, sizes[1] + 6),
        (mdat, sizes[2] - 8),
    ] {
        bytes[at..at + 4].copy_from_slice(&size.to_be_bytes());
    }
    bytes.splice(mdat..mdat, b"\0\0\0\x10idat".iter().copied().chain(grid));
    bytes[iloc + 8] = 1;
    for index in (0..3).rev() {
        let entry = iloc + 16 + index * 14;
        let start = if index == 2 {
            0
        } else {
            number(&bytes, entry + 6) + 22
        };
        bytes[entry + 6..entry + 10].copy_from_slice(&start.to_be_bytes());
        bytes.splice(entry + 2..entry + 2, [0, u8::from(index == 2)]);
    }
    bytes
}

#[test]
fn heic_inline_grid_checks_metadata_completion_and_tile_extents() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("phone.HEIF");
    let mut bytes = inline_grid(fixture::still(true, true, 13));
    fs::write(&path, &bytes)?;
    assert!(metadata::complete(
        &fs::File::open(&path)?,
        bytes.len() as u64
    ));
    assert_eq!(pixels(&bytes)?.dimensions(), (100, 210));
    assert_eq!(check_quality(dir.path(), io::sink())?.inspected, 1);
    let entry = offset(&bytes, b"iloc") + 12 + 32;
    bytes[entry + 11] = 1; // offset 1, length 8 in an eight-byte idat
    fs::write(&path, &bytes)?;
    assert!(!metadata::complete(
        &fs::File::open(&path)?,
        bytes.len() as u64
    ));
    assert!(pixels(&bytes).is_err());
    assert_eq!(check_metadata(dir.path(), io::sink())?, 2);
    Ok(())
}

#[test]
fn heic_inspection_reports_private_blocks_and_rejects_wrong_extension() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let bytes = blue_grid();
    fs::write(dir.path().join("sky.heic"), &bytes)?;
    let mut report = Vec::new();
    assert_eq!(check_metadata(dir.path(), &mut report)?, 1);
    let text = String::from_utf8(report).expect("report");
    assert!(text.contains("XMP") && !text.contains("PRIVATE"), "{text}");
    fs::write(dir.path().join("wrong.avif"), &bytes)?;
    fs::write(dir.path().join("broken.HEIC"), b"bad")?;
    let report = check_quality(dir.path(), io::sink())?;
    assert_eq!(
        (report.inspected, report.unsupported, report.unreadable),
        (1, 1, 1)
    );
    Ok(())
}

#[test]
fn heic_rejects_invalid_frames_hdr_and_excessive_memory() {
    let bytes = fixture::still(true, false, 13);
    for (limit, budget) in [(20_999, 1_000_000), (100_000, 8 * (21_000 + 16_384) - 1)] {
        assert_eq!(
            heif::decode(Codec::Hevc, &bytes, (100, 210, 6), limit, budget)
                .expect_err("limit")
                .kind(),
            ErrorKind::FileTooLarge
        );
    }
    assert!(pixels(&fixture::still(true, false, 16)).is_err());
    let mut damaged = bytes.clone();
    let media = offset(&bytes, b"mdat");
    damaged[media + 4..media + 8].fill(0);
    assert!(pixels(&damaged).is_err());
    let mut wrong = bytes.clone();
    let tile = offset(&bytes, b"ispe");
    wrong[tile + 11] = 64;
    assert!(pixels(&wrong).is_err());
    let mut missing = bytes.clone();
    let rows = missing.len() - 6;
    missing[rows] = 1;
    assert!(pixels(&missing).is_err());
}
