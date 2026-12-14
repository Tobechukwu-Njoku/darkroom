//! Exercise the on-disk protocol on real directory descriptors.
use std::{fs as disk, os::unix::fs::PermissionsExt, path::Path};

use super::*;
use crate::jsenv::Env;

const TALL: &[u8] = include_bytes!("../../../tests/fixtures/tall.png");
const SMALL: &[u8] = include_bytes!("../../../tests/fixtures/400.webp");
const LARGE: &[u8] = include_bytes!("../../../tests/fixtures/2000.webp");
const AVIF: &[u8] = include_bytes!("../../../tests/fixtures/wide.avif");
const PATH: &str = "film/tall.png";

fn put(
    cache: &Path,
    index: &mut Index,
    path: &str,
    w: u32,
    format: &str,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    let photo = index.get_mut(path).expect("known photo");
    let file = format!("v3-{}-{w}.{format}", source_key(path, photo.source));
    let target = cache.join(&file);
    disk::write(&target, bytes)?;
    photo.variants.push(Variant {
        w,
        format: format.to_owned(),
        file,
        hash: digest(bytes),
        bytes: bytes.len() as u64,
        stamp: None,
    });
    Ok(target)
}

fn warm(root: &Path) -> io::Result<(Config, Library, PathBuf)> {
    let (cfg, _) = crate::startup_at(&Env::empty(), root).expect("test config");
    disk::create_dir_all(cfg.photos_dir.join("film"))?;
    disk::write(cfg.photos_dir.join(PATH), TALL)?;
    let mut initial = Library::scan(&cfg, None, None)?;
    let variant = put(
        &cfg.cache_dir,
        &mut initial.photos,
        PATH,
        400,
        "webp",
        SMALL,
    )?;
    disk::write(
        cfg.cache_dir.join(INDEX),
        serde_json::to_vec(&initial.photos)?,
    )?;
    let library = Library::scan(&cfg, None, None)?;
    assert!(library.photos[PATH].variants[0].stamp.is_some());
    Ok((cfg, library, variant))
}

#[test]
fn paused_manifest_foreign_data_and_read_failures_keep_verified_variants() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, mut library, _) = warm(root.path())?;
    let path = cfg.cache_dir.join(INDEX);
    let mut update = library.photos.clone();
    put(&cfg.cache_dir, &mut update, PATH, 2000, "webp", LARGE)?;
    let full = serde_json::to_vec(&update)?;
    let (prefix, suffix) = full.split_at(full.len() / 2);
    let mut writer = File::create(&path)?;
    writer.write_all(prefix)?;
    disk::write(cfg.photos_dir.join("new.png"), TALL)?;
    library = Library::scan(&cfg, Some(&library), None)?;
    assert_eq!(disk::read(&path)?, prefix);
    assert_eq!(library.photos[PATH].variants.len(), 1);
    assert!(library.photos.contains_key("new.png"));
    writer.write_all(suffix)?;
    drop(writer);
    library = Library::scan(&cfg, Some(&library), None)?;
    assert_eq!(library.photos[PATH].variants.len(), 2);
    assert!(
        read_index(&files::root(&cfg.cache_dir)?)?
            .1
            .contains_key("new.png")
    );

    let mut foreign = serde_json::to_value(&update)?;
    foreign[PATH]["futureField"] = serde_json::json!(true);
    for bad in [
        b"not JSON".as_slice(),
        br#"{"foreign":true}"#,
        &serde_json::to_vec(&foreign)?,
    ] {
        disk::write(&path, bad)?;
        library = Library::scan(&cfg, Some(&library), None)?;
        assert_eq!(disk::read(&path)?, bad);
        assert_eq!(library.photos[PATH].variants.len(), 2);
    }
    File::create(&path)?.set_len(MAX_INDEX + 1)?;
    library = Library::scan(&cfg, Some(&library), None)?;
    assert_eq!(disk::metadata(&path)?.len(), MAX_INDEX + 1);
    assert_eq!(library.photos[PATH].variants.len(), 2);
    disk::write(&path, &full)?;
    disk::set_permissions(&path, disk::Permissions::from_mode(0o000))?;
    library = Library::scan(&cfg, Some(&library), None)?;
    disk::set_permissions(&path, disk::Permissions::from_mode(0o600))?;
    assert_eq!(library.photos[PATH].variants.len(), 2);
    assert_eq!(disk::read(&path)?, full);
    disk::write(cfg.photos_dir.join(PATH), AVIF)?;
    disk::write(&path, b"{")?;
    let changed = Library::scan(&cfg, Some(&library), None)?;
    assert_eq!(changed.photos[PATH].variants.len(), 0);
    Ok(())
}

#[test]
fn producer_lock_survives_rename_and_retries_merge_the_latest_index() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, library, _) = warm(root.path())?;
    let producer = files::root(&cfg.cache_dir)?;
    producer.lock()?;
    let (stamp, mut update) = read_index(&producer)?;
    disk::write(cfg.photos_dir.join("new.png"), TALL)?;
    let pending = Library::scan(&cfg, Some(&library), None)?;
    assert_eq!(pending.photos[PATH].variants.len(), 1);
    assert_eq!(stamp, read_index(&producer)?.0);
    put(&cfg.cache_dir, &mut update, PATH, 2000, "webp", LARGE)?;
    persist(&producer, &serde_json::to_vec(&update)?, stamp)?;
    assert!(persist(&producer, b"{}", stamp).is_err());
    assert!(persist(&producer, b"{}", None).is_err());
    let busy = Library::scan(&cfg, Some(&pending), None)?;
    assert_eq!(busy.photos[PATH].variants.len(), 1);
    drop(producer);
    let merged = Library::scan(&cfg, Some(&busy), None)?;
    assert_eq!(merged.photos[PATH].variants.len(), 2);
    let (_, saved) = read_index(&files::root(&cfg.cache_dir)?)?;
    assert!(saved.contains_key("new.png"));
    assert_eq!(saved[PATH].variants.len(), 2);
    Ok(())
}

#[test]
fn incomplete_scans_keep_the_cache_and_reconcile_healthy_siblings() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _, variant) = warm(root.path())?;
    let path = cfg.cache_dir.join(INDEX);
    let original = disk::read(&path)?;
    let offline = root.path().join("offline");
    disk::rename(&cfg.photos_dir, &offline)?;
    let missing = Library::scan(&cfg, None, None)?;
    assert!(missing.photos.is_empty());
    assert_eq!(disk::read(&path)?, original);
    assert_eq!(disk::read(&variant)?, SMALL);
    disk::rename(offline, &cfg.photos_dir)?;
    let restored = Library::scan(&cfg, Some(&missing), None)?;
    assert_eq!(restored.photos[PATH].variants.len(), 1);
    let dir = cfg.photos_dir.join("film");
    let sibling = cfg.photos_dir.join("fauna");
    disk::create_dir(&sibling)?;
    disk::set_permissions(&dir, disk::Permissions::from_mode(0o000))?;
    disk::write(sibling.join("new.png"), TALL)?;
    let partial = Library::scan(&cfg, Some(&restored), None)?;
    disk::set_permissions(&dir, disk::Permissions::from_mode(0o700))?;
    assert!(partial.photos.contains_key("fauna/new.png"));
    let (_, saved) = read_index(&files::root(&cfg.cache_dir)?)?;
    assert!(saved.contains_key("fauna/new.png"));
    assert_eq!(saved[PATH].variants.len(), 1);
    let recovered = Library::scan(&cfg, Some(&partial), None)?;
    assert_eq!(recovered.photos[PATH].variants.len(), 1);
    let file = cfg.photos_dir.join(PATH);
    disk::set_permissions(&file, disk::Permissions::from_mode(0o000))?;
    disk::remove_file(sibling.join("new.png"))?;
    let _ = Library::scan(&cfg, Some(&recovered), None)?;
    disk::set_permissions(&file, disk::Permissions::from_mode(0o600))?;
    let (_, saved) = read_index(&files::root(&cfg.cache_dir)?)?;
    assert!(!saved.contains_key("fauna/new.png"));
    assert_eq!(saved[PATH].variants.len(), 1);
    assert_eq!(disk::read(variant)?, SMALL);
    Ok(())
}

#[test]
fn confirmed_changes_prune_even_rejected_variants_and_nothing_else() -> io::Result<()> {
    for replace in [false, true] {
        let root = tempfile::tempdir()?;
        let (cfg, library, variant) = warm(root.path())?;
        let other = variant.with_extension("webp.bak");
        disk::write(&other, b"unrelated")?;
        disk::write(&variant, b"bad")?;
        let pruned = Library::scan(&cfg, Some(&library), None)?;
        assert_eq!(pruned.photos[PATH].variants.len(), 0);
        assert_eq!(
            read_index(&files::root(&cfg.cache_dir)?)?.1[PATH]
                .variants
                .len(),
            0
        );
        assert!(variant.exists());
        if replace {
            disk::write(cfg.photos_dir.join(PATH), AVIF)?;
        } else {
            disk::remove_file(cfg.photos_dir.join(PATH))?;
        }
        let _ = Library::scan(&cfg, None, None)?;
        assert!(!variant.exists());
        assert_eq!(disk::read(other)?, b"unrelated");
    }
    Ok(())
}

#[test]
fn heif_variants_require_av1_even_with_the_right_hash_and_size() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _, _) = warm(root.path())?;
    disk::write(cfg.photos_dir.join("wide.avif"), AVIF)?;
    let mut library = Library::scan(&cfg, None, None)?;
    let mut hevc = AVIF.to_owned();
    hevc[8..12].copy_from_slice(b"heic");
    assert_eq!(
        imagesize::blob_size(&hevc).expect("dimensions"),
        imagesize::blob_size(AVIF).expect("dimensions")
    );
    put(
        &cfg.cache_dir,
        &mut library.photos,
        "wide.avif",
        400,
        "avif",
        &hevc,
    )?;
    put(
        &cfg.cache_dir,
        &mut library.photos,
        "wide.avif",
        800,
        "avif",
        AVIF,
    )?;
    disk::write(
        cfg.cache_dir.join(INDEX),
        serde_json::to_vec(&library.photos)?,
    )?;
    let checked = Library::scan(&cfg, None, None)?;
    let variants = &checked.photos["wide.avif"].variants;
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0].w, 800);
    Ok(())
}
#[test]
fn fit_inside_respects_both_limits_without_upscaling() {
    let file = tempfile::tempfile().expect("source");
    let source = Stamp::read(&file).expect("stat");
    for (width, height, w, expected) in [
        (1800, 3600, 2000, (1200, 2400)),
        (600, 900, 1200, (600, 900)),
        (1500, 1000, 800, (800, 533)),
        (1000, 1500, 400, (400, 600)),
        (1, 3000, 400, (1, 2400)),
        (4000, 4000, 1600, (1600, 1600)),
    ] {
        let photo = Photo {
            source,
            width,
            height,
            orientation: 1,
            variants: vec![],
        };
        assert_eq!(photo.fit(w), expected);
    }
}

#[test]
fn transient_metadata_io_preserves_warm_entries_until_a_successful_retry() -> io::Result<()> {
    struct FailOnce<'a> {
        file: &'a File,
        failed: &'a mut bool,
        during_exif: bool,
    }
    impl Read for FailOnce<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.during_exif && !std::mem::replace(self.failed, true) {
                return Err(io::Error::other("transient header read"));
            }
            self.file.read(buf)
        }
    }
    impl Seek for FailOnce<'_> {
        fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
            if self.during_exif
                && pos == io::SeekFrom::End(0)
                && !std::mem::replace(self.failed, true)
            {
                return Err(io::Error::other("transient EXIF seek"));
            }
            self.file.seek(pos)
        }
    }
    for during_exif in [false, true] {
        let root = tempfile::tempdir()?;
        let (cfg, warm, variant) = warm(root.path())?;
        let original = warm.photos[PATH].source;
        disk::write(cfg.photos_dir.join("healthy.png"), TALL)?;
        let mut failed = false;
        // Restart with a populated disk index and no in-memory shortcuts.
        let mut probe = |file: &File| {
            if Stamp::read(file)? == original {
                metadata::dimensions(FailOnce {
                    file,
                    failed: &mut failed,
                    during_exif,
                })
            } else {
                metadata::dimensions(file)
            }
        };
        let partial = Library::scan_with(&cfg, None, None, &mut probe)?;
        assert!(partial.uncertain(PATH));
        assert!(!partial.photos.contains_key(PATH));
        assert!(partial.photos.contains_key("healthy.png"));
        let saved = read_index(&files::root(&cfg.cache_dir)?)?.1;
        assert_eq!(saved[PATH].source, original);
        assert_eq!(saved[PATH].width, 1800);
        assert_eq!(saved[PATH].variants.len(), 1);
        assert!(saved.contains_key("healthy.png"));
        assert_eq!(disk::read(variant)?, SMALL);
        let recovered = Library::scan_with(&cfg, Some(&partial), None, &mut probe)?;
        assert!(failed);
        assert_eq!(recovered.photos[PATH], warm.photos[PATH]);
    }
    Ok(())
}
