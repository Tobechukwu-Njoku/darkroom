//! Staged synthetic photos only. No site, cache, or credentials required.
use std::fs;
use std::io::{self, Cursor, Write};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use darkroom::photos::{QualityReport, check_quality};
use image::{ImageFormat, RgbImage};

const JPEG: &[u8] = include_bytes!("fixtures/square.jpeg");

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbImage::new(width, height)
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("synthetic PNG");
    bytes.into_inner()
}

fn run(root: &Path, args: &[&str], status: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_darkroom"))
        .current_dir(root)
        .env_clear()
        .env("CACHE_DIR", root.join("cache"))
        .arg("check-quality")
        .args(args)
        .output()
        .expect("run check");
    let stdout = String::from_utf8(output.stdout).expect("report");
    let stderr = String::from_utf8(output.stderr).expect("diagnostics");
    assert_eq!(output.status.code(), Some(status), "{stdout} {stderr}");
    assert!(!stderr.contains("PRIVATE") && !stdout.contains("PRIVATE"));
    assert!(!stderr.contains("filename"));
    assert!(!root.join("cache").exists());
    stdout
}

#[test]
fn advice_uses_long_edge_and_never_follows_links() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let folder = root.join("PRIVATE/album");
    fs::create_dir_all(&folder)?;
    fs::create_dir(root.join(".env"))?; // Normal startup cannot read this.
    fs::write(folder.join("pano.PNG"), png(800, 30))?;
    fs::write(folder.join("portrait.png"), png(15, 1600))?;
    for name in [".hidden.jpg", "notes.txt", "pano.xmp", "photo.jpg.bak"] {
        fs::write(folder.join(name), b"PRIVATE")?;
    }
    symlink("../..", folder.join("loop"))?;
    symlink("portrait.png", folder.join("copy.jpg"))?;
    symlink("PRIVATE", root.join("alias"))?;
    assert_eq!(run(root, &["alias/album"], 2), "");
    assert!(run(root, &["PRIVATE"], 0).starts_with("2 inspected, 0 small"));

    let small = png(799, 63);
    fs::write(folder.join("filename\nhere.png"), &small)?;
    let out = run(root, &["PRIVATE"], 1);
    assert!(
        out.contains(r#""album/filename\nhere.png" advice: small (799×63)"#),
        "{out}"
    );
    assert!(out.contains("at least 800 px"));
    assert_eq!(fs::read(folder.join("filename\nhere.png"))?, small);
    Ok(())
}

#[test]
fn detects_bad_payloads_and_separates_unsupported_from_small() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("good.JPEG"), JPEG)?;
    fs::write(root.join("partial.jpg"), &JPEG[..JPEG.len() - 2])?;
    let mut damaged = png(40, 30);
    // Keep plausible dimensions and an intact IEND, break the compressed pixels.
    let pos = damaged.windows(4).position(|b| b == b"IDAT").expect("IDAT");
    damaged[pos + 4] = 0;
    fs::write(root.join("bad.png"), damaged)?;
    fs::write(root.join("filename.webp"), b"PRIVATE")?;
    fs::write(root.join("wrong.png"), JPEG)?;
    for name in ["raw.NEF", "phone.HEIC", "scan.tiff"] {
        fs::write(root.join(name), b"PRIVATE")?;
    }
    let out = run(root, &["."], 1);
    assert!(out.contains("unreadable or corrupt: check permissions"));
    assert!(out.contains("export as JPEG, PNG or WebP"));
    assert!(
        out.contains("1 inspected, 1 small, 3 unreadable, 4 unsupported, 0 incomplete"),
        "{out}"
    );
    let report = check_quality(root, io::sink())?;
    assert_eq!(
        report,
        QualityReport {
            inspected: 1,
            small: 1,
            unreadable: 3,
            unsupported: 4,
            incomplete: 0
        }
    );
    assert_eq!(report.status(), 1);
    Ok(())
}

#[test]
fn valid_png_over_chunk_budget_is_incomplete_instead_of_corrupt() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let original = png(800, 2);
    // Two unfiltered RGB rows. Only the split of this zlib stream changes.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::none());
    encoder.write_all(&[0; 2 * (1 + 800 * 3)])?;
    let pixels = encoder.finish()?;
    // IHDR and IEND take two of the 4,096 available chunks.
    for (count, status) in [(4094, 0), (4095, 2)] {
        let mut bytes = original[..33].to_vec();
        let mut rest = pixels.as_slice();
        for index in 1..=count {
            let len = if index == count { rest.len() } else { 1 };
            bytes.extend(u32::try_from(len).expect("small chunk").to_be_bytes());
            let start = bytes.len();
            bytes.extend(b"IDAT");
            bytes.extend(&rest[..len]);
            bytes.extend(crc32fast::hash(&bytes[start..]).to_be_bytes());
            rest = &rest[len..];
        }
        bytes.extend(&original[original.len() - 12..]);
        let decoded = image::load_from_memory(&bytes).expect("valid split PNG");
        assert_eq!(decoded.to_rgb8(), RgbImage::new(800, 2));
        fs::write(temp.path().join("split.png"), bytes)?;
        let out = run(temp.path(), &["."], status);
        assert!(out.contains("0 unreadable"), "{out}");
        if status == 2 {
            assert!(out.contains("incomplete: inspection limit"), "{out}");
            assert!(out.contains("1 incomplete"), "{out}");
        }
    }
    Ok(())
}

#[test]
fn avif_inspection_checks_late_compatible_brands_and_the_primary_item() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut bytes = include_bytes!("fixtures/wide.avif").to_vec();
    // Keep ftyp the same length and the media offsets unchanged.
    bytes[8..28].copy_from_slice(b"mif1\0\0\0\0mif1miafavif");
    fs::write(dir.path().join("late.avif"), &bytes)?;
    let mut corrupt = bytes.clone();
    let media = bytes.windows(4).position(|s| s == b"mdat").expect("media");
    corrupt[media + 4..].fill(0);
    fs::write(dir.path().join("corrupt.avif"), corrupt)?;
    let mut other = bytes.clone();
    let item = bytes.windows(4).position(|s| s == b"av01").expect("item");
    other[item..item + 4].copy_from_slice(b"hvc1");
    fs::write(dir.path().join("wrong-codec.avif"), other)?;
    bytes[24..28].copy_from_slice(b"heic");
    fs::write(dir.path().join("no-brand.avif"), bytes)?;
    let out = run(dir.path(), &["."], 1);
    assert!(
        out.contains(r#""late.avif" advice: small (32×16)"#),
        "{out}"
    );
    assert!(
        out.contains("1 inspected, 1 small, 1 unreadable, 2 unsupported, 0 incomplete"),
        "{out}"
    );
    Ok(())
}

#[test]
fn avif_inspection_decodes_the_frame_and_limits_the_uncropped_canvas() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut bytes = include_bytes!("fixtures/crop.avif").to_vec();
    let locate = |tag: &[u8]| bytes.windows(4).position(|s| s == tag).expect("box");
    let start = locate(b"mdat") + 4;
    let width = locate(b"ispe") + 8;
    bytes[start..].fill(0);
    fs::write(dir.path().join("bad.avif"), &bytes)?;
    bytes[width..width + 4].copy_from_slice(&4_000_000u32.to_be_bytes());
    fs::write(dir.path().join("large.avif"), &bytes)?;
    let report = check_quality(dir.path(), io::sink())?;
    assert_eq!(
        (report.inspected, report.unreadable, report.incomplete),
        (0, 1, 1)
    );
    Ok(())
}

#[test]
fn accepts_supported_originals_including_rotated_webp() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    for name in [
        "wide.gif",
        "wide.avif",
        "rotated.webp",
        "lossless.webp",
        "lossy.webp",
        "rotated.png",
    ] {
        fs::write(
            temp.path().join(name),
            fs::read(Path::new("tests/fixtures").join(name))?,
        )?;
    }
    let mut out = Vec::new();
    let report = check_quality(temp.path(), &mut out)?;
    assert_eq!(report.inspected, 6, "{}", String::from_utf8_lossy(&out));
    Ok(())
}

#[test]
fn incomplete_overrides_advice_and_never_reports_an_empty_success() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for args in [&[][..], &[""], &[".", "."], &["missing"]] {
        assert_eq!(run(root, args, 2), "");
    }
    assert!(run(root, &["."], 2).contains("no photos found"));
    fs::write(root.join("small.jpg"), JPEG)?;
    fs::File::create(root.join("oversize.jpg"))?.set_len(64 * 1024 * 1024 + 1)?;
    let mut huge = png(1, 1);
    huge[16..20].copy_from_slice(&50_000_001_u32.to_be_bytes());
    fs::write(root.join("huge.png"), huge)?;
    fs::create_dir_all(root.join("nested/".repeat(17)))?;
    let out = run(root, &["."], 2);
    assert!(out.contains("depth limit"));
    assert!(
        out.contains("1 inspected, 1 small, 0 unreadable, 0 unsupported, 3 incomplete"),
        "{out}"
    );
    Ok(())
}
