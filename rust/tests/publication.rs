//! Exercise the real offline command with synthetic private inputs.
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

fn photo(width: u32, tagged: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, 1);
    if tagged {
        encoder
            .add_text_chunk("Comment".into(), "PRIVATE".into())
            .expect("text");
    }
    let mut writer = encoder.write_header().expect("header");
    writer
        .write_image_data(&vec![128; width as usize])
        .expect("pixels");
    writer.finish().expect("end");
    bytes
}

fn site() -> io::Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    fs::create_dir_all(dir.path().join("photos/PRIVATE album"))?;
    fs::create_dir(dir.path().join("config"))?;
    fs::write(
        dir.path().join(".env"),
        "SITE_NAME=PRIVATE\nABOUT_BIO=PRIVATE\nGALLERIES=auto\n",
    )?;
    Ok(dir)
}

fn command(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_darkroom"));
    cmd.env_clear()
        .arg("--app-root")
        .arg(root)
        .arg("check-publication");
    cmd
}

fn run(root: &Path, cmd: &mut Command, status: i32) -> String {
    let output = cmd.output().expect("check");
    let stdout = String::from_utf8(output.stdout).expect("summary");
    let stderr = String::from_utf8(output.stderr).expect("diagnostics");
    for stream in [&stdout, &stderr] {
        assert!(!stream.contains("PRIVATE"));
        assert!(!stream.contains(root.to_str().expect("scratch folder")));
        assert!(!stream.contains('@'));
    }
    assert_eq!(output.status.code(), Some(status), "{stdout} {stderr}");
    assert!(stderr.is_empty() || stderr.contains("usage:"), "{stderr}");
    assert!(!root.join(".cache").exists());
    stdout
}

#[test]
fn large_still_webp_with_a_zero_tail_preserves_privacy_findings() -> io::Result<()> {
    let dir = site()?;
    let root = dir.path();
    let photos = root.join("photos/PRIVATE album");
    let path = photos.join("export.webp");
    let (w, h) = (6144_u32, 4096_u32);
    let bytes = webpx::EncoderConfig::new()
        .quality(80.)
        .thread_level(0)
        .encode_rgb(&vec![80; (w * h * 3) as usize], w, h, webpx::Unstoppable)
        .expect("encode a solid 25 MP photo");
    assert_eq!(&bytes[12..16], b"VP8 ");
    let len = u32::from_le_bytes(bytes[16..20].try_into().expect("length")) as usize;
    let frame = &bytes[20..20 + len];
    assert!(frame.ends_with(&[0; 3]));
    fs::write(&path, &bytes)?;
    let check = |expected| -> io::Result<String> {
        let mut report = Vec::new();
        let status = darkroom::photos::check_metadata(&photos, &mut report)?;
        let report = String::from_utf8(report).expect("report");
        assert_eq!(status, expected, "{report}");
        assert!(!report.contains("PRIVATE"));
        Ok(report)
    };
    assert!(check(0)?.contains("1 inspected, 0 flagged, 0 incomplete"));

    // Extended canvas, same coded frame, private metadata after the image.
    let mut tagged = bytes[..12].to_vec();
    tagged.extend(b"VP8X\x0a\0\0\0\x04\0\0\0");
    tagged.extend(&(w - 1).to_le_bytes()[..3]);
    tagged.extend(&(h - 1).to_le_bytes()[..3]);
    tagged.extend(&bytes[12..]);
    tagged.extend(b"XMP \x07\0\0\0PRIVATE\0");
    let size = u32::try_from(tagged.len() - 8).expect("RIFF size");
    tagged[4..8].copy_from_slice(&size.to_le_bytes());
    fs::write(&path, &tagged)?;
    let report = check(1)?;
    assert!(report.contains("flagged: XMP") && report.contains("0 incomplete"));
    let out = run(root, &mut command(root), 1);
    assert!(out.contains("Metadata — 1 inspected, 1 flagged."));
    assert!(!out.contains("incomplete"));

    tagged[24] ^= 1; // canvas no longer matches the VP8 frame
    fs::write(&path, &tagged)?;
    check(2)?;
    fs::write(&path, &bytes[..bytes.len() - 4])?;
    check(2)?;

    // Preserve the frame header and first partition, but omit all tokens.
    let partition = u32::from_le_bytes([frame[0], frame[1], frame[2], 0]) >> 5;
    let mut damaged = bytes.clone();
    damaged[30 + partition as usize..].fill(0);
    fs::write(&path, &damaged)?;
    check(2)?;
    // A nonzero token and plausible lengths still need a successful decode.
    let short = 10 + partition + 4;
    damaged.truncate(20 + (short + short % 2) as usize);
    damaged[30 + partition as usize] = 1;
    damaged[16..20].copy_from_slice(&short.to_le_bytes());
    damaged[4..8].copy_from_slice(&(12 + short + short % 2).to_le_bytes());
    fs::write(&path, &damaged)?;
    check(2)?;

    let mut oversized = bytes;
    oversized[26..30].copy_from_slice(&[0, 32, 0, 32]); // 8192 × 8192
    fs::write(&path, &oversized)?;
    assert!(check(2)?.contains("inspection limit"));
    Ok(())
}

#[test]
fn optional_contact_and_startup_protection_are_reported_offline() -> io::Result<()> {
    let dir = site()?;
    let root = dir.path();
    let bytes = photo(800, false);
    let file = root.join("photos/PRIVATE album/PRIVATE.png");
    fs::write(&file, &bytes)?;
    let out = run(root, &mut command(root), 0);
    let public = "At startup these settings would make originals and their metadata public.";
    let protected = "At startup these settings would protect originals.";
    let caveat = "This check cannot verify protection on a running site. Restart Darkroom after changing protection settings.";
    assert!(out.contains("Contact off (optional)") && out.contains(public));
    assert!(out.contains(caveat) && !out.contains(protected));
    assert!(out.contains("Site settings accepted") && out.contains("0 flagged"));

    let settings = root.join("config/appearance.json");
    fs::write(&settings, r#"{"protectOriginals":"unmarked"}"#)?;
    let out = run(root, &mut command(root), 0);
    assert!(out.contains(protected) && out.contains("unmarked zoom copies"));
    assert!(out.contains(caveat) && !out.contains(public));
    assert!(out.contains("Previous downloads cannot be revoked"));
    let mut override_mode = command(root);
    override_mode.env("PROTECT_ORIGINALS", "true");
    let out = run(root, &mut override_mode, 2);
    assert!(out.contains("original protection unverified") && !out.contains(protected));

    fs::write(root.join("config/watermark.png"), photo(4, false))?;
    fs::write(
        root.join("config/appearance.json"),
        r#"{"protectOriginals":true}"#,
    )?;
    let mut cmd = command(root);
    cmd.env("GMAIL_USER", "PRIVATE@example.invalid");
    assert!(run(root, &mut cmd, 1).contains("GMAIL_APP_PASSWORD"));
    cmd.env("GMAIL_APP_PASSWORD", root)
        .env("CONTACT_TO", "PRIVATE")
        .env("SMTP_HOST", "PRIVATE.invalid");
    assert!(run(root, &mut cmd, 1).contains("Contact off"));
    cmd.env("CONTACT_TO", "PRIVATE@example.invalid");
    let out = run(root, &mut cmd, 0);
    assert!(out.contains("Delivery not tested") && out.contains(protected));
    assert!(out.contains("watermarked zoom copies"));
    assert!(out.contains(caveat) && !out.contains(public));
    assert!(!out.contains("Original protection enabled"));
    cmd.env("PROTECT_ORIGINALS", "false")
        .env("SMTP_SECURE", "false");
    let out = run(root, &mut cmd, 1);
    assert!(out.contains(public) && out.contains("SMTP_SECURE"));
    assert!(out.contains(caveat) && !out.contains(protected));
    assert_eq!(fs::read(file)?, bytes);
    Ok(())
}

#[test]
fn advice_and_flags_survive_broken_and_incomplete_entries() -> io::Result<()> {
    let dir = site()?;
    let root = dir.path();
    let folder = root.join("photos/PRIVATE album");
    let photo_path = folder.join("PRIVATE\n.png");
    fs::write(&photo_path, photo(799, false))?;
    let out = run(root, &mut command(root), 1);
    assert!(out.contains("Advice for small photos (1)") && !out.contains("incomplete"));
    let tagged = photo(800, true);
    fs::write(&photo_path, &tagged)?;
    let out = run(root, &mut command(root), 1);
    assert!(out.contains("1 flagged") && !out.contains("small"));

    fs::write(folder.join("PRIVATE.jpg"), b"PRIVATE")?;
    fs::write(folder.join("PRIVATE.heic"), b"PRIVATE")?;
    symlink(&photo_path, folder.join("PRIVATE-link.png"))?;
    let out = run(root, &mut command(root), 2);
    assert!(out.contains("1 flagged") && out.contains("skipped entries separately (3)"));
    assert!(out.contains("1 unreadable or corrupt") && out.contains("1 unsupported"));
    assert!(!out.contains("No photos found"));
    assert_eq!(fs::read(photo_path)?, tagged);
    Ok(())
}

#[test]
fn distinguish_empty_misplaced_missing_and_limited_photos() -> io::Result<()> {
    let dir = site()?;
    let root = dir.path();
    assert!(run(root, &mut command(root), 2).contains("No photos found"));
    let other = root.join("PRIVATE");
    let mut cmd = command(root);
    cmd.env("PHOTOS_DIR", &other);
    assert!(run(root, &mut cmd, 2).contains("folder permissions"));
    fs::create_dir(&other)?;
    let path = other.join("PRIVATE.png");
    fs::write(&path, photo(800, false))?;
    assert!(run(root, &mut cmd, 1).contains("Galleries look empty"));
    fs::File::create(path)?.set_len(64 * 1024 * 1024 + 1)?;
    let out = run(root, &mut cmd, 2);
    assert!(out.contains("1 incomplete") && !out.contains("No photos found"));
    assert!(!out.contains("unreadable or corrupt"));
    Ok(())
}

#[test]
fn invalid_settings_and_arguments_never_echo_private_input() -> io::Result<()> {
    let dir = site()?;
    let root = dir.path();
    fs::write(
        root.join("photos/PRIVATE album/PRIVATE.png"),
        photo(800, true),
    )?;
    let mut cmd = command(root);
    assert_eq!(run(root, cmd.arg("PRIVATE"), 2), "");
    let out = run(root, command(root).env("SMTP_PORT", "PRIVATE"), 2);
    assert!(out.contains("SMTP_PORT") && out.contains("1 flagged"));
    let out = run(root, command(root).env("PUBLIC_URL", "PRIVATE"), 1);
    assert!(out.contains("Settings warning"));
    fs::write(root.join("config/appearance.json"), r#"{"PRIVATE":true}"#)?;
    assert!(run(root, &mut command(root), 2).contains("appearance.json"));
    fs::write(root.join("config/content.json"), "PRIVATE")?;
    assert!(run(root, &mut command(root), 2).contains("content.json"));
    fs::remove_file(root.join(".env"))?;
    fs::create_dir(root.join(".env"))?;
    assert!(run(root, &mut command(root), 2).contains("Settings incomplete"));
    Ok(())
}
