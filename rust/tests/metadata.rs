//! Synthetic metadata on tiny test photos. Exercise the installed CLI contract.
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

const JPEG: &[u8] = include_bytes!("fixtures/square.jpeg");
const PNG: &[u8] = include_bytes!("fixtures/tall.png");
const WEBP: &[u8] = include_bytes!("fixtures/rotated.webp");

fn run(dir: &Path, args: &[&str], status: i32) -> String {
    let (code, stdout) = capture(dir, args);
    assert_eq!(code, status, "{stdout}");
    stdout
}

fn capture(dir: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_darkroom"))
        .env_clear()
        .env("CACHE_DIR", dir.join("cache"))
        .current_dir(dir)
        .arg("check-metadata")
        .args(args)
        .output()
        .expect("run check");
    let stdout = String::from_utf8(out.stdout).expect("report");
    let stderr = String::from_utf8(out.stderr).expect("errors");
    assert!(!stdout.contains("PRIVATE") && !stderr.contains("PRIVATE"));
    assert!(!dir.join("cache").exists());
    (out.status.code().expect("exit code"), stdout)
}

fn entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
    out.extend(tag.to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(value.to_le_bytes());
}

fn tagged() -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x03\0".to_vec();
    entry(&mut tiff, 0x013b, 2, 8, 110); // artist
    entry(&mut tiff, 0x8769, 4, 1, 50); // Exif IFD
    entry(&mut tiff, 0x8825, 4, 1, 92); // GPS IFD
    tiff.extend([0, 0, 0, 0, 3, 0]);
    entry(&mut tiff, 0x9286, 7, 8, 110); // user comment
    entry(&mut tiff, 0xa431, 2, 8, 110); // camera serial
    entry(&mut tiff, 0xa435, 2, 8, 110); // lens serial
    tiff.extend([0, 0, 0, 0, 1, 0]);
    entry(&mut tiff, 0x0002, 5, 3, 118); // latitude
    tiff.extend([0; 4]);
    tiff.extend(b"PRIVATE\0");
    for n in [42_u32, 1, 13, 1, 7, 1] {
        tiff.extend(n.to_le_bytes());
    }
    tiff
}

fn app1(payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 2).expect("small segment");
    let mut bytes = vec![0xff, 0xe1];
    bytes.extend(len.to_be_bytes());
    bytes.extend(payload);
    bytes
}

fn jpeg(tiff: &[u8]) -> Vec<u8> {
    let segment = app1(&[b"Exif\0\0", tiff].concat());
    [&JPEG[..2], &segment, &JPEG[2..]].concat()
}

#[test]
fn sensitive_fields_are_flagged_in_either_directory() {
    let tmp = tempfile::tempdir().expect("stage");
    let mut failures = Vec::new();
    for (tag, category) in [
        (0x013b, "owner/creator"),
        (0x8298, "owner/creator"),
        (0xa430, "owner/creator"),
        (0xa431, "serial number"),
        (0xa435, "serial number"),
        (0xa420, "image ID"),
        (0x0132, "timestamp"),
        (0x9003, "timestamp"),
        (0x9004, "timestamp"),
        (0x927c, "maker notes"),
        (0x9286, "free text"),
        (0x010e, "free text"),
    ] {
        for subdirectory in [false, true] {
            let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
            if subdirectory {
                entry(&mut tiff, 0x8769, 4, 1, 26);
                tiff.extend([0, 0, 0, 0, 1, 0]);
            }
            let offset = if subdirectory { 44 } else { 26 };
            let kind = if matches!(tag, 0x927c | 0x9286) { 7 } else { 2 };
            entry(&mut tiff, tag, kind, 8, offset);
            tiff.extend([0; 4]);
            tiff.extend(b"PRIVATE\0");
            fs::write(tmp.path().join("one.jpg"), jpeg(&tiff)).expect("one isolated field");
            let (code, report) = capture(tmp.path(), &["."]);
            let expected =
                format!("\"one.jpg\" flagged: {category}\n1 inspected, 1 flagged, 0 incomplete\n");
            if code != 1 || report != expected {
                failures.push(format!(
                    "tag {tag:#06x}, EXIF subdirectory {subdirectory}, exit {code}: {report}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn png(tag: &[u8], body: &[u8]) -> Vec<u8> {
    let n = PNG.len() - 12; // place after IDAT, just before IEND
    let mut bytes = PNG[..n].to_vec();
    bytes.extend(
        u32::try_from(body.len())
            .expect("small chunk")
            .to_be_bytes(),
    );
    bytes.extend(tag);
    bytes.extend(body);
    bytes.extend(crc32fast::hash(&bytes[n + 4..]).to_be_bytes());
    bytes.extend(&PNG[n..]);
    bytes
}

fn webp(tiff: &[u8]) -> Vec<u8> {
    let pos = WEBP.windows(4).position(|w| w == b"EXIF").expect("EXIF");
    let mut bytes = WEBP[..pos + 4].to_vec();
    bytes.extend(u32::try_from(tiff.len()).expect("small EXIF").to_le_bytes());
    bytes.extend(tiff);
    let size = u32::try_from(bytes.len() - 8).expect("small WebP");
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    bytes
}

#[test]
fn clean_and_tagged_originals_are_unchanged_and_site_settings_are_ignored() {
    let tmp = tempfile::tempdir().expect("temporary site");
    let dir = tmp.path();
    fs::create_dir(dir.join(".env")).expect("unreadable as a file");
    let staged = dir.join("stage/about");
    fs::create_dir_all(&staged).expect("stage");
    for (name, bytes) in [
        ("plain.jpeg", JPEG),
        ("plain.png", PNG),
        ("rotated.webp", WEBP),
        ("zero-tail.webp", include_bytes!("fixtures/400.webp")),
        ("large-zero-tail.webp", include_bytes!("fixtures/2000.webp")),
        ("rotated.png", include_bytes!("fixtures/rotated.png")),
    ] {
        fs::write(staged.join(name), bytes).expect("fixture");
    }
    assert_eq!(
        run(dir, &["stage"], 0),
        "6 inspected, 0 flagged, 0 incomplete\n"
    );

    let tagged = jpeg(&tagged());
    let file = staged.join("one\n\x1b.JPG");
    fs::write(&file, &tagged).expect("tagged photo");
    let report = run(dir, &["stage"], 1);
    assert_eq!(report.lines().count(), 2);
    assert!(!report.contains('\x1b'));
    assert!(!report.contains("stage/"));
    assert!(report.contains("about/one\\n"));
    assert!(report.contains("GPS, free text, owner/creator, serial number"));
    assert!(report.contains("7 inspected, 1 flagged, 0 incomplete"));
    assert_eq!(fs::read(file).expect("original"), tagged);
}

#[test]
fn late_metadata_and_opaque_text_are_flagged_without_values() {
    let tmp = tempfile::tempdir().expect("stage");
    let dir = tmp.path();
    let xmp = app1(b"http://ns.adobe.com/xap/1.0/\0PRIVATE");
    let end = JPEG.len() - 2;
    fs::write(
        dir.join("late.jpg"),
        [&JPEG[..end], &xmp, &JPEG[end..]].concat(),
    )
    .expect("XMP");
    fs::write(dir.join("late.png"), png(b"eXIf", &tagged())).expect("GPS");
    fs::write(dir.join("tagged.webp"), webp(&tagged())).expect("WebP");
    // Big-endian TIFF with a single Artist field.
    let artist = b"MM\0*\0\0\0\x08\0\x01\x01\x3b\0\x02\0\0\0\x08\0\0\0\x1a\0\0\0\0PRIVATE\0";
    fs::write(dir.join("artist.jpeg"), jpeg(artist)).expect("artist");
    fs::write(
        dir.join("text.png"),
        png(b"iTXt", b"Title\0\0\0\0\0PRIVATE"),
    )
    .expect("text");
    let report = run(dir, &["."], 1);
    assert_eq!(report.matches("GPS").count(), 2);
    for category in ["XMP", "owner/creator", "PNG text", "5 flagged"] {
        assert!(report.contains(category), "{report}");
    }
}

#[test]
fn incomplete_beats_findings_and_never_follows_links() {
    let tmp = tempfile::tempdir().expect("stage");
    let dir = tmp.path();
    fs::create_dir(dir.join("outside")).expect("outside");
    fs::write(dir.join("outside/secret.jpg"), jpeg(&tagged())).expect("outside photo");
    fs::create_dir(dir.join("stage")).expect("stage");
    symlink("../outside", dir.join("stage/link")).expect("dir link");
    symlink("../outside/secret.jpg", dir.join("stage/link.jpg")).expect("file link");
    symlink("stage", dir.join("alias")).expect("parent link");
    fs::create_dir(dir.join("stage/child")).expect("child");
    fs::write(dir.join("stage/child/sample.jpg"), JPEG).expect("child photo");
    run(dir, &["alias/child"], 2);
    fs::remove_file(dir.join("stage/child/sample.jpg")).expect("remove sample");
    run(dir, &["alias/."], 2);
    let report = run(dir, &["stage"], 2);
    assert!(report.contains("0 inspected, 0 flagged, 2 incomplete"));
    assert!(!report.contains("GPS") && !report.contains("secret"));
    fs::write(dir.join("stage/inside.jpg"), jpeg(&tagged())).expect("inside photo");
    let report = run(dir, &["stage"], 2);
    assert!(report.contains("1 inspected, 1 flagged, 2 incomplete"));
    assert!(report.contains("GPS"));
}

#[test]
fn missing_unsupported_damaged_and_oversized_are_never_clean() {
    let tmp = tempfile::tempdir().expect("stage");
    let dir = tmp.path();
    for args in [&[][..], &["."], &["gone"], &[".", "extra"]] {
        run(dir, args, 2);
    }
    let mut alias = b"II*\0\x08\0\0\0\x06\0".to_vec();
    for tag in 1..=6 {
        entry(&mut alias, tag, 2, 50_000, 86);
    }
    alias.resize(50_086, 0);
    let mut crc = png(b"eXIf", &tagged());
    let last = crc.len() - 13;
    crc[last] ^= 1;
    let mut duplicate = jpeg(&tagged());
    duplicate.splice(2..2, app1(&[b"Exif\0\0".as_slice(), &tagged()].concat()));
    for (name, bytes) in [
        ("bad.jpg", jpeg(b"PRIVATE")),
        ("offset.jpg", jpeg(b"II*\0\xff\xff\xff\xff")),
        ("truncated.jpg", JPEG[..JPEG.len() - 2].to_vec()),
        ("empty.jpg", vec![0xff, 0xd8, 0xff, 0xd9]),
        ("duplicate.jpeg", duplicate),
        ("alias.jpg", jpeg(&alias)),
        ("bad.png", crc),
        ("bad.webp", WEBP[..WEBP.len() - 2].to_vec()),
        ("broken-exif.webp", webp(b"II*\0\0\0\0\0")),
        (
            "unsupported.avif",
            include_bytes!("fixtures/wide.avif").to_vec(),
        ),
        (
            "disguised.png",
            include_bytes!("fixtures/wide.gif").to_vec(),
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, bytes).expect("fixture");
        assert!(run(dir, &["."], 2).contains("1 incomplete"), "{name}");
        fs::remove_file(path).expect("remove fixture");
    }
    fs::File::create(dir.join("huge.jpg"))
        .expect("sparse")
        .set_len(65 * 1024 * 1024)
        .expect("limit");
    assert!(run(dir, &["."], 2).contains("inspection limit"));
}
