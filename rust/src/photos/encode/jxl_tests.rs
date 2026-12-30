use std::{
    fs,
    io::{self, Cursor, ErrorKind, Write},
};

use crate::photos::{check_metadata, check_quality, jxl, metadata};
use zune_core::{
    bit_depth::BitDepth,
    colorspace::{ColorCharacteristics, ColorSpace},
    options::EncoderOptions,
};

#[path = "../../../tests/fixtures/jxl.rs"]
mod fixture;
use fixture::{append, container, encode};
pub(super) use fixture::{blue, private_blue};

const BUDGET: usize = 16 * 1024 * 1024;

#[test]
fn jxl_lossy_xyb_and_lossless_grey() -> io::Result<()> {
    // cjxl 0.11.2 -d 1 --num_threads=0 -x color_space=RGB_D65_SRG_Rel_SRG
    // on P6, 32×16, max 255, filled with RGB (181,100,79).
    let lossy = [
        0xff, 0x0a, 0xc3, 0x07, 0x00, 0x13, 0x88, 0x02, 0x00, 0xdc, 0x00, 0xb5, 0x9f, 0x20, 0x00,
        0x00, 0x15, 0x2a, 0xa3, 0x8c, 0x1b, 0xbc, 0x9c, 0xeb, 0xf9, 0xf2, 0x43, 0x87, 0xc5, 0xb4,
        0x8d, 0xeb, 0x0c, 0x6d, 0xb5, 0x6d, 0x61, 0x09, 0x63, 0xb3, 0xbd, 0x30, 0x48, 0x48, 0x38,
        0x43, 0xdc, 0xcd, 0xbd, 0x44, 0xcd, 0xd3, 0x12, 0xc0, 0xb1, 0x01, 0x7b, 0x0a, 0xca, 0x00,
        0xc3, 0x58, 0x00, 0x54, 0x92, 0x00,
    ];
    let image = jxl::decode(&lossy, Some((32, 16, 1)), BUDGET)?;
    let pixel = image.get_pixel(8, 8).0;
    for (sample, expected) in pixel.into_iter().zip([181, 100, 79, 255]) {
        assert!(sample.abs_diff(expected) <= 4, "{pixel:?}");
    }
    let grey = encode(
        &[96; 32 * 16],
        EncoderOptions::new(32, 16, ColorSpace::Luma, BitDepth::Eight),
        ColorCharacteristics::sRGB,
        false,
    );
    let image = jxl::decode(&grey, None, BUDGET)?;
    assert_eq!(image.get_pixel(8, 8).0, [96, 96, 96, 255]);
    Ok(())
}

#[test]
fn jxl_rejects_animation_and_large_canvas_before_reading_frame_data() -> io::Result<()> {
    // Raw codestream headers only. The 13-bit size form encodes 8192 on
    // each side, followed by default metadata and transform flags.
    let mut large = [0; 12];
    let size = 1u64 | (8191 << 2);
    let header = 0x0aff | (size << 17) | (size << 35) | (3 << 50);
    large[..8].copy_from_slice(&header.to_le_bytes());
    assert_eq!(
        metadata::dimensions(Cursor::new(large))?,
        Some((8192, 8192, 1))
    );
    assert_eq!(
        jxl::decode(&large, None, BUDGET)
            .expect_err("canvas")
            .kind(),
        ErrorKind::FileTooLarge
    );

    // Compact 32×16 size, extra fields with animation and a default
    // 100 Hz clock. The decoder must never try to read a first frame.
    let mut animated = [0; 12];
    let header = 0x0aff_u64
        | (3 << 16)
        | (3 << 25)
        | (1 << 31)
        | (1 << 37)
        | (1 << 48)
        | (7 << 51)
        | (1 << 56);
    animated[..8].copy_from_slice(&header.to_le_bytes());
    assert_eq!(
        metadata::dimensions(Cursor::new(animated))?,
        Some((32, 16, 1))
    );
    assert_eq!(
        jxl::decode(&animated, None, BUDGET)
            .expect_err("animation")
            .kind(),
        ErrorKind::Unsupported
    );
    Ok(())
}

#[test]
fn jxl_orients_linear_16_bit_alpha_before_quantising() -> io::Result<()> {
    // 100/65535 rounds to zero at eight bits, but to 5 after sRGB conversion.
    let mut samples = [100u16, 32768, 0, 32896].repeat(32 * 16);
    samples[..4].copy_from_slice(&[65535, 0, 0, 65535]);
    let mut raw = encode(
        &samples
            .into_iter()
            .flat_map(u16::to_ne_bytes)
            .collect::<Vec<_>>(),
        EncoderOptions::new(32, 16, ColorSpace::RGBA, BitDepth::Sixteen).set_intensity_target(200.),
        ColorCharacteristics::Linear,
        false,
    );
    // zune's non-default intensity enables extra fields. Orientation
    // starts at bit 44 after the signature, size and two metadata flags.
    assert_eq!(raw[5] & 0x78, 8);
    raw[5] |= 5 << 4;
    for bytes in [&raw, &container(&raw, false), &container(&raw, true)] {
        let layout = metadata::dimensions(Cursor::new(bytes))?;
        assert_eq!(layout, Some((16, 32, 6)));
        let image = jxl::decode(bytes, layout, BUDGET)?;
        assert_eq!(image.dimensions(), (16, 32));
        assert_eq!(image.get_pixel(15, 0).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(1, 1).0, [5, 188, 0, 128]);
    }
    Ok(())
}

#[test]
fn jxl_converts_display_p3_and_rejects_hdr() -> io::Result<()> {
    let patch = |transfer| {
        encode(
            &[181, 100, 79].repeat(32 * 16),
            EncoderOptions::new(32, 16, ColorSpace::RGB, BitDepth::Eight),
            transfer,
            true,
        )
    };
    let still = jxl::decode(&patch(ColorCharacteristics::sRGB), None, BUDGET)?;
    let pixel = still.get_pixel(8, 8).0;
    for (sample, expected) in pixel.into_iter().zip([193, 95, 73, 255]) {
        assert!(sample.abs_diff(expected) <= 2, "{pixel:?}");
    }
    for transfer in [ColorCharacteristics::PQ, ColorCharacteristics::HLG] {
        assert_eq!(
            jxl::decode(&patch(transfer), None, BUDGET)
                .expect_err("HDR")
                .kind(),
            ErrorKind::Unsupported
        );
    }
    Ok(())
}

#[test]
fn jxl_checks_extents_identity_and_allocation_limits() -> io::Result<()> {
    let raw = blue(32, 16);
    let mut extra = raw.clone();
    extra.push(0);
    let mut wrong = container(&raw, true);
    wrong[43] = 1; // first jxlp starts at index one
    let mut duplicate = container(&raw, false);
    append(&mut duplicate, *b"jxlc", &raw);
    let mut missing = container(&raw, true);
    missing[55] = 0; // no last flag
    let mut cut = container(&raw, false);
    cut.pop();
    for bytes in [
        extra,
        wrong,
        duplicate,
        missing,
        cut,
        raw[..raw.len() - 1].to_vec(),
    ] {
        assert!(jxl::decode(&bytes, None, BUDGET).is_err());
        assert!(jxl::probe(Cursor::new(bytes), true).is_err());
    }
    assert!(jxl::decode(&raw, Some((32, 16, 2)), BUDGET).is_err());
    assert_eq!(
        jxl::decode(&raw, None, 32 * 16 * 4)
            .expect_err("tracked buffers")
            .kind(),
        ErrorKind::FileTooLarge
    );
    assert_eq!(
        jxl::decode(&raw, None, 1).expect_err("budget").kind(),
        ErrorKind::FileTooLarge
    );
    let file = tempfile::tempfile()?;
    (&file).write_all(&raw)?;
    assert!(metadata::complete(&file, raw.len() as u64));
    file.set_len(raw.len() as u64 - 1)?;
    assert!(!metadata::complete(&file, raw.len() as u64 - 1));
    Ok(())
}

#[test]
fn jxl_oversized_exif_reports_inspection_limit() -> io::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("large.jxl");
    let mut bytes = container(&blue(32, 16), false);
    // Four-byte TIFF offset followed by a block one byte over the limit.
    let mut exif = b"\0\0\0\0II*\0\x08\0\0\0".to_vec();
    exif.resize(4 + 256 * 1024 + 1, 0);
    append(&mut bytes, *b"Exif", &exif);
    fs::write(path, bytes)?;
    let mut report = Vec::new();
    assert_eq!(check_metadata(folder.path(), &mut report)?, 2);
    let text = String::from_utf8(report).expect("report");
    assert!(
        text.contains(r#""large.jxl" incomplete: inspection limit"#),
        "{text}"
    );
    Ok(())
}

#[test]
fn jxl_inspection_checks_late_private_boxes_and_decodes_pixels() -> io::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("sky.JXL");
    let raw = blue(32, 16);
    fs::write(&path, &raw)?;
    assert_eq!(check_metadata(folder.path(), io::sink())?, 0);
    let mut bytes = container(&raw, false);
    append(&mut bytes, *b"xml ", b"PRIVATE");
    let exif = b"\0\0\0\0II*\0\x08\0\0\0\x01\0\x3b\x01\x02\0\x08\0\0\0\x1a\0\0\0\0\0\0\0PRIVATE\0";
    for compressed in [false, true] {
        let mut photo = bytes.clone();
        if compressed {
            let mut brob = b"Exif".to_vec();
            brotli::CompressorWriter::new(&mut brob, 4096, 3, 20).write_all(exif)?;
            append(&mut photo, *b"brob", &brob);
        } else {
            append(&mut photo, *b"Exif", exif);
        }
        fs::write(&path, photo)?;
        let mut report = Vec::new();
        assert_eq!(check_metadata(folder.path(), &mut report)?, 1);
        let text = String::from_utf8(report).expect("report");
        assert!(
            text.contains("XMP") && text.contains("owner/creator") && !text.contains("PRIVATE"),
            "{text}"
        );
    }
    fs::write(folder.path().join("wrong.png"), &raw)?;
    fs::write(folder.path().join("cut.jxl"), &bytes[..bytes.len() - 1])?;
    let report = check_quality(folder.path(), io::sink())?;
    assert_eq!(
        (report.inspected, report.unsupported, report.unreadable),
        (1, 1, 1)
    );
    assert_eq!(check_metadata(folder.path(), io::sink())?, 2);
    Ok(())
}
