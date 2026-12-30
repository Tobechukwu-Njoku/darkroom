use super::{tests::fixture, *};
use crate::{Env, photos::colour::Colour, startup_at};
use image::Rgba;
use moxcms::ColorProfile;
use std::fs;

fn png16(
    width: u32,
    height: u32,
    samples: &[u16],
    profile: Option<ColorProfile>,
    cicp: Option<[u8; 4]>,
) -> Vec<u8> {
    let mut info = png::Info::with_size(width, height);
    info.color_type = if samples.len() == (width * height * 3) as usize {
        png::ColorType::Rgb
    } else {
        png::ColorType::Rgba
    };
    info.bit_depth = png::BitDepth::Sixteen;
    info.icc_profile = profile.map(|p| p.encode().expect("ICC").into());
    let mut bytes = Vec::new();
    let mut writer = png::Encoder::with_info(&mut bytes, info)
        .expect("encoder")
        .write_header()
        .expect("header");
    if let Some(data) = cicp {
        writer.write_chunk(png::chunk::cICP, &data).expect("cICP");
    }
    let raw: Vec<_> = samples.iter().flat_map(|v| v.to_be_bytes()).collect();
    writer.write_image_data(&raw).expect("pixels");
    writer.finish().expect("PNG");
    bytes
}

fn check(pixel: Rgba<u8>, expected: [u8; 4]) {
    for (value, target) in pixel.0.into_iter().zip(expected) {
        assert!(value.abs_diff(target) <= 1, "{pixel:?} vs {expected:?}");
    }
    assert_eq!(pixel[3], expected[3]);
}

#[test]
fn display_p3_rgb16_keeps_near_boundary_red() -> io::Result<()> {
    // Inverse sRGB transfer, P3 to sRGB matrix (red = 1.22494 R -
    // 0.22494 G), then sRGB transfer. Rounding first gives red near 1.
    let bytes = png16(
        1,
        1,
        &[27880, 59753, 34000],
        Some(ColorProfile::new_display_p3()),
        None,
    );
    let result = resize(&bytes, &fixture(1, 1, 1), 400)?;
    check(*result.get_pixel(0, 0), [10, 236, 120, 255]);
    Ok(())
}

#[test]
fn linear_rgba16_keeps_shadows_alpha_and_rotation_across_blocks() -> io::Result<()> {
    let mut linear = colour::profile(None, Colour::LinearSrgb)?.expect("linear RGB");
    linear.cicp = None; // Exercise the ICC tone curves alone.
    let mut samples = [128, 129, 64, 32768].repeat(4100);
    samples[4096 * 4..4100 * 4].copy_from_slice(&[16384, 32768, 65535, 129].repeat(4));
    let bytes = png16(2050, 2, &samples, Some(linear), None);
    let result = resize(&bytes, &fixture(2, 2050, 6), 400)?;
    assert_eq!(result.dimensions(), (2, 2050));
    // sRGB's linear toe maps both 128 and 129 to 6. An early conversion
    // to u8 would separate these adjacent values into 0 and 13.
    check(*result.get_pixel(1, 0), [6, 6, 3, 128]);
    check(*result.get_pixel(0, 2049), [137, 188, 255, 1]);
    Ok(())
}

#[test]
fn png_declarations_are_bounded_and_unsupported_signals_fail_closed() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (cfg, _) = startup_at(&Env::empty(), dir.path()).expect("config");
    fs::create_dir_all(&cfg.photos_dir)?;
    for (name, cicp, expected) in [
        ("plain.png", None, Some([108, 233, 132, 255])),
        ("srgb.png", Some([1, 13, 0, 1]), Some([108, 233, 132, 255])),
        ("p3.png", Some([12, 13, 0, 1]), Some([10, 236, 120, 255])),
        ("linear.png", Some([1, 8, 0, 1]), Some([174, 245, 191, 255])),
        ("pq.png", Some([9, 16, 0, 1]), None),
        ("limited.png", Some([1, 13, 0, 0]), None),
    ] {
        let bytes = png16(1, 1, &[27880, 59753, 34000], None, cicp);
        fs::write(cfg.photos_dir.join(name), &bytes)?;
        let library = Library::scan(&cfg, None, None)?;
        let photo = &library.photos[name];
        let pixels = resize(&bytes, photo, 400);
        if let Some(expected) = expected {
            check(*pixels?.get_pixel(0, 0), expected);
        } else {
            assert!(pixels.is_err());
        }
    }
    let gray = ColorProfile::new_gray_with_gamma(2.2)
        .encode()
        .expect("gray");
    assert!(colour::profile(Some(&gray), Colour::Normal).is_err());
    assert!(colour::profile(None, Colour::Icc16).is_err());
    Ok(())
}

#[test]
fn png_cicp_overrides_fallback_icc_in_either_order() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (cfg, _) = startup_at(&Env::empty(), dir.path()).expect("config");
    fs::create_dir_all(&cfg.photos_dir)?;
    for (signal, fallback, samples, expected) in [
        (
            [1, 8, 0, 1],
            ColorProfile::new_srgb(),
            [32768; 3],
            Some([188, 188, 188, 255]),
        ),
        (
            [1, 13, 0, 1],
            ColorProfile::new_display_p3(),
            [27880, 59753, 34000],
            Some([108, 233, 132, 255]),
        ),
        (
            [12, 13, 0, 1],
            ColorProfile::new_srgb(),
            [27880, 59753, 34000],
            Some([10, 236, 120, 255]),
        ),
        ([9, 16, 0, 1], ColorProfile::new_srgb(), [32768; 3], None),
    ] {
        let mut bytes = png16(1, 1, &samples, Some(fallback), Some(signal));
        // The encoder writes IHDR, iCCP, cICP, IDAT. Move the 16-byte cICP
        // chunk intact ahead of iCCP for the second pass.
        let length = u32::from_be_bytes(bytes[33..37].try_into().expect("length")) as usize;
        let end = 33 + 12 + length + 16;
        assert_eq!(&bytes[37..41], b"iCCP");
        assert_eq!(&bytes[end - 12..end - 8], b"cICP");
        for name in ["icc-first.png", "cicp-first.png"] {
            fs::write(cfg.photos_dir.join(name), &bytes)?;
            let library = Library::scan(&cfg, None, None)?;
            let photo = &library.photos[name];
            let pixels = resize(&bytes, photo, 400);
            if let Some(expected) = expected {
                check(*pixels?.get_pixel(0, 0), expected);
            } else {
                assert!(pixels.is_err());
            }
            assert_ne!(photo.colour, Colour::Normal);
            assert_ne!(photo.colour, Colour::Icc16);
            bytes[33..end].rotate_right(16);
        }
    }
    Ok(())
}

fn malformed_icc8() -> Vec<u8> {
    let mut broken = Vec::new();
    let mut encoder = png::Encoder::new(&mut broken, 1, 1);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().expect("header");
    writer
        .write_chunk(png::chunk::iCCP, b"RGB\0\0broken")
        .expect("invalid compressed profile");
    writer.write_image_data(&[81, 168, 61]).expect("pixel");
    writer.finish().expect("PNG");
    broken
}

#[test]
fn protected_upgrade_retires_copies_of_png_with_unreadable_icc8() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("PROTECT_ORIGINALS", "unmarked");
    let (cfg, _) = startup_at(&env, dir.path()).expect("config");
    fs::create_dir_all(&cfg.photos_dir)?;
    let path = "broken.png";
    let broken = malformed_icc8();
    fs::write(cfg.photos_dir.join(path), &broken)?;
    let mut old = Library::scan(&cfg, None, None)?;
    old.photos.get_mut(path).expect("photo").colour = Colour::Normal;
    let index = cfg.cache_dir.join("manifest.json");
    fs::write(&index, serde_json::to_vec(&old.photos)?)?;
    // The old PNG decoder discarded the malformed compressed profile and
    // produced a seemingly valid protected copy of unconverted samples.
    let webp = encode(
        &RgbaImage::from_pixel(1, 1, Rgba([81, 168, 61, 255])),
        "webp",
    )?;
    manifest::publish(&old, path, 400, "webp", &webp)?;
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&index)?)?;
    let file = cfg
        .cache_dir
        .join(before[path]["variants"][0]["file"].as_str().expect("copy"));
    assert!(file.exists());
    let current = Library::scan(&cfg, None, None)?;
    assert!(current.protected());
    assert_eq!(current.photos[path].id, old.photos[path].id);
    assert_eq!(current.photos[path].variants, []);
    assert!(!file.exists());
    let job = Job {
        path: path.into(),
        source: current.photos[path].source,
        w: 400,
        format: "webp",
    };
    assert!(job.run(&current).is_err());
    assert_eq!(Library::scan(&cfg, None, None)?.photos[path].variants, []);
    assert_eq!(fs::read(cfg.photos_dir.join(path))?, broken);
    Ok(())
}

#[test]
fn eight_bit_png_icc_uses_a_new_cache_key() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (cfg, _) = startup_at(&Env::empty(), dir.path()).expect("config");
    fs::create_dir_all(&cfg.photos_dir)?;
    let bytes = tests::profiled_png(ColorProfile::new_display_p3().encode().expect("ICC"));
    fs::write(cfg.photos_dir.join("good.png"), &bytes)?;
    let library = Library::scan(&cfg, None, None)?;
    let good = &library.photos["good.png"];
    assert_eq!(good.colour, Colour::Icc8);
    Job {
        path: "good.png".into(),
        source: good.source,
        w: 400,
        format: "webp",
    }
    .run(&library)?;
    let warm = Library::scan(&cfg, None, None)?;
    let key = manifest::source_key("good.png", good.source);
    assert_ne!(
        warm.photos["good.png"].variants[0].file,
        format!("v3-{key}-400.webp")
    );
    Ok(())
}

#[test]
fn only_affected_copies_are_retired_and_rebuilt_on_upgrade() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("PROTECT_ORIGINALS", "unmarked");
    let (cfg, _) = startup_at(&env, dir.path()).expect("config");
    fs::create_dir_all(&cfg.photos_dir)?;
    let wide = png16(
        32,
        16,
        &[27880, 59753, 34000].repeat(512),
        Some(ColorProfile::new_display_p3()),
        None,
    );
    fs::write(cfg.photos_dir.join("wide.png"), &wide)?;
    let plain = RgbaImage::from_pixel(32, 16, Rgba([108, 233, 132, 255]));
    fs::write(cfg.photos_dir.join("plain.png"), tests::png(&plain))?;
    // Simulate the pre-upgrade producer, including its protected cache key.
    let mut old = Library::scan(&cfg, None, None)?;
    old.photos.get_mut("wide.png").expect("photo").colour = Colour::Normal;
    let index = cfg.cache_dir.join("manifest.json");
    fs::write(&index, serde_json::to_vec(&old.photos)?)?;
    let webp = encode(&plain, "webp")?;
    for path in ["plain.png", "wide.png"] {
        manifest::publish(&old, path, 400, "webp", &webp)?;
    }
    manifest::publish(&old, "wide.png", 400, "avif", &encode(&plain, "avif")?)?;
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&index)?)?;
    let current = Library::scan(&cfg, None, None)?;
    let photo = &current.photos["wide.png"];
    assert_eq!(photo.id, old.photos["wide.png"].id);
    assert_eq!(photo.colour, Colour::Icc16);
    assert_eq!(photo.variants, []);
    let unaffected = &current.photos["plain.png"].variants[0];
    assert_eq!(unaffected.file, before["plain.png"]["variants"][0]["file"]);
    for variant in before["wide.png"]["variants"].as_array().expect("copies") {
        assert!(
            !cfg.cache_dir
                .join(variant["file"].as_str().expect("file"))
                .exists()
        );
    }
    for format in ["webp", "avif"] {
        Job {
            path: "wide.png".into(),
            source: photo.source,
            w: 400,
            format,
        }
        .run(&current)?;
    }
    let warm = Library::scan(&cfg, None, None)?;
    let rebuilt = &warm.photos["wide.png"].variants;
    assert_eq!(rebuilt.len(), 2);
    assert_ne!(rebuilt[0].file, before["wide.png"]["variants"][0]["file"]);
    assert_ne!(rebuilt[0].hash, unaffected.hash);
    let copy = image::open(cfg.cache_dir.join(&rebuilt[0].file)).expect("WebP");
    assert!(copy.to_rgb8().get_pixel(16, 8)[0].abs_diff(10) <= 5);
    assert_eq!(fs::read(cfg.photos_dir.join("wide.png"))?, wide);
    Ok(())
}
