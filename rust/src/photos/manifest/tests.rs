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
        tint: None,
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
fn staged_decode_never_grants_serving_authority() -> io::Result<()> {
    use crate::photos::{Writes, webp::CHECKS};
    use notify::{
        Event, EventKind,
        event::{AccessKind, AccessMode},
    };
    let root = tempfile::tempdir()?;
    let (cfg, warm, _) = warm(root.path())?;
    let cache = files::root(&cfg.cache_dir)?;
    let mut both = read_index(&cache)?.1;
    let path = put(&cfg.cache_dir, &mut both, PATH, 2000, "webp", LARGE)?;
    let writes = Writes::default();
    let close = |file| {
        let event =
            Event::new(EventKind::Access(AccessKind::Close(AccessMode::Write))).add_path(file);
        assert!(writes.observe(&cfg.photos_dir, Ok(event)));
    };
    CHECKS.set(0);
    let other = cfg
        .cache_dir
        .join(format!("v3-{}-2000.webp", "0".repeat(64)));
    disk::write(&other, LARGE)?;
    close(other);
    assert_eq!(Library::scan(&cfg, Some(&warm), Some(&writes))?, warm);
    let outside = root.path().join(path.file_name().expect("cache name"));
    disk::write(&outside, LARGE)?;
    close(outside.clone());
    let ignored = Library::scan(&cfg, Some(&warm), Some(&writes))?;
    assert_eq!(ignored, warm);
    assert_eq!(CHECKS.get(), 0);
    let second = put(&cfg.cache_dir, &mut both.clone(), PATH, 2400, "webp", LARGE)?;
    std::fs::remove_file(&second)?;
    std::os::unix::fs::symlink(&outside, &second)?;
    close(second.clone());
    assert_eq!(Library::scan(&cfg, Some(&warm), Some(&writes))?, warm);
    assert_eq!(CHECKS.get(), 0, "never follow a staged symlink");
    std::fs::remove_file(&second)?;
    disk::write(&second, LARGE)?;
    close(second);
    close(path.clone());
    let staged = Library::scan(&cfg, Some(&warm), Some(&writes))?;
    assert_eq!(staged.photos, warm.photos);
    assert_eq!(read_index(&cache)?.1[PATH].variants.len(), 1);
    assert_eq!(
        CHECKS.get(),
        1,
        "validate one closed, owned WebP while the manifest is unchanged"
    );
    CHECKS.set(0);
    disk::write(cfg.cache_dir.join(INDEX), serde_json::to_vec(&both)?)?;
    let published = Library::scan(&cfg, Some(&staged), Some(&writes))?;
    assert_eq!(published.photos[PATH].variants.len(), 2);
    assert_eq!(
        CHECKS.get(),
        0,
        "first manifest addition repeated the staged decode"
    );

    let mut damaged = LARGE.to_vec();
    damaged[100] ^= 1;
    disk::write(&path, damaged)?;
    let rejected = Library::scan(&cfg, Some(&staged), Some(&writes))?;
    assert_eq!(
        rejected.photos, warm.photos,
        "fresh hash required after staging"
    );
    Ok(())
}

#[test]
fn readded_webp_rechecks_bytes_and_geometry_without_redecoding() -> io::Result<()> {
    use crate::photos::webp::CHECKS;
    let root = tempfile::tempdir()?;
    let (cfg, warm, _) = warm(root.path())?;
    let cache = files::root(&cfg.cache_dir)?;
    let small = read_index(&cache)?.1;
    let mut both = small.clone();
    let path = put(&cfg.cache_dir, &mut both, PATH, 2000, "webp", LARGE)?;
    let swap = |records: &Index, previous: &Library| -> io::Result<Library> {
        disk::write(cfg.cache_dir.join(INDEX), serde_json::to_vec(records)?)?;
        Library::scan(&cfg, Some(previous), None)
    };
    CHECKS.set(0);
    let mut published = swap(&both, &warm)?;
    assert_eq!(published.photos[PATH].variants.len(), 2);
    assert_eq!(CHECKS.get(), 1);
    for _ in 0..3 {
        let removed = swap(&small, &published)?;
        assert_eq!(removed.photos[PATH].variants.len(), 1);
        published = swap(&both, &removed)?;
        assert_eq!(published.photos[PATH].variants.len(), 2);
        assert_eq!(CHECKS.get(), 1, "same verified WebP content and dimensions");
    }
    let removed = swap(&small, &published)?;
    let modified = path.metadata()?.modified()?;
    let mut damaged = LARGE.to_vec();
    damaged[100] ^= 1;
    disk::write(&path, damaged)?;
    File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    let rejected = swap(&both, &removed)?;
    assert_eq!(
        rejected.photos[PATH].variants.len(),
        1,
        "old hash cannot authorize changed bytes"
    );
    disk::write(&path, LARGE)?;
    let restored = swap(&both, &rejected)?;
    assert_eq!(restored.photos[PATH].variants.len(), 2);
    disk::write(cfg.photos_dir.join("wide.avif"), AVIF)?;
    let more = Library::scan(&cfg, Some(&restored), None)?;
    let mut records = read_index(&cache)?.1;
    put(
        &cfg.cache_dir,
        &mut records,
        "wide.avif",
        2000,
        "webp",
        LARGE,
    )?;
    let mismatched = swap(&records, &more)?;
    assert_eq!(
        mismatched.photos["wide.avif"].variants.len(),
        0,
        "digest alone cannot authorize the wrong display geometry"
    );
    Ok(())
}

#[test]
fn duplicated_slots_are_checked_once_and_conflicts_are_rejected() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _) = crate::startup_at(&Env::empty(), root.path()).expect("config");
    disk::create_dir_all(&cfg.photos_dir)?;
    disk::write(cfg.photos_dir.join("wide.avif"), AVIF)?;
    let mut records = Library::scan(&cfg, None, None)?.photos;
    for w in LADDER {
        for (format, bytes) in [
            ("avif", AVIF),
            (
                "webp",
                include_bytes!("../../../tests/fixtures/lossy.webp").as_slice(),
            ),
        ] {
            put(&cfg.cache_dir, &mut records, "wide.avif", w, format, bytes)?;
        }
    }
    let slots = &mut records.get_mut("wide.avif").expect("source").variants;
    let originals = slots.clone();
    for _ in 0..10 {
        slots.extend_from_slice(&originals);
    }
    for expected in [12, 10] {
        if expected == 10 {
            let slots = &mut records.get_mut("wide.avif").expect("source").variants;
            slots[0].bytes += 1;
            slots.last_mut().expect("last duplicate").hash.clear();
        }
        disk::write(cfg.cache_dir.join(INDEX), serde_json::to_vec(&records)?)?;
        VERIFY_CALLS.set(0);
        let result = Library::scan(&cfg, None, None)?;
        assert_eq!(
            VERIFY_CALLS.get(),
            expected,
            "resolve duplicate slots before opening or decoding any file"
        );
        assert_eq!(result.photos["wide.avif"].variants.len(), expected);
        assert_eq!(
            read_index(&files::root(&cfg.cache_dir)?)?.1["wide.avif"]
                .variants
                .len(),
            expected
        );
    }
    Ok(())
}

#[test]
fn unreadable_derivative_is_isolated_on_cold_and_warm_scans() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, warm, variant) = warm(root.path())?;
    let other = "film/z.png";
    let gone = "film/old.png";
    for name in [other, gone] {
        disk::write(cfg.photos_dir.join(name), TALL)?;
    }
    let cache = files::root(&cfg.cache_dir)?;
    let initial = Library::scan(&cfg, Some(&warm), None)?;
    let mut records = read_index(&cache)?.1;
    put(&cfg.cache_dir, &mut records, other, 400, "webp", SMALL)?;
    let obsolete = put(&cfg.cache_dir, &mut records, gone, 400, "webp", SMALL)?;
    disk::write(cfg.cache_dir.join(INDEX), serde_json::to_vec(&records)?)?;
    disk::remove_file(cfg.photos_dir.join(gone))?;
    disk::set_permissions(&variant, disk::Permissions::from_mode(0o000))?;
    if File::open(&variant).is_ok() {
        return Ok(()); // privileged runner
    }
    let cold = Library::scan(&cfg, None, None)?;
    assert_eq!(
        cold.photos[other].variants.len(),
        1,
        "A's permission error must not block B's cold admission"
    );
    assert_eq!(cold.photos[PATH].variants.len(), 0);
    let saved = read_index(&cache)?.1;
    assert_eq!(saved[PATH], records[PATH]);
    assert!(!saved.contains_key(gone) && !obsolete.exists());
    let mut update = saved;
    put(&cfg.cache_dir, &mut update, other, 2000, "webp", LARGE)?;
    put(&cfg.cache_dir, &mut update, PATH, 2000, "webp", LARGE)?;
    disk::write(cfg.cache_dir.join(INDEX), serde_json::to_vec(&update)?)?;
    let refreshed = Library::scan(&cfg, Some(&initial), None)?;
    assert_eq!(refreshed.photos[PATH].variants.len(), 1);
    assert_eq!(refreshed.photos[PATH].variants[0].w, 2000);
    assert_eq!(refreshed.photos[other].variants.len(), 2);
    assert_ne!(
        refreshed.photos[other].revision(other),
        cold.photos[other].revision(other)
    );
    assert_eq!(read_index(&cache)?.1[PATH], update[PATH]);
    disk::set_permissions(&variant, disk::Permissions::from_mode(0o600))?;
    let recovered = Library::scan(&cfg, Some(&refreshed), None)?;
    assert_eq!(recovered.photos[PATH].variants.len(), 2);
    assert!(
        recovered.photos[PATH]
            .variants
            .iter()
            .all(|v| v.stamp.is_some())
    );
    Ok(())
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
fn replacing_a_photo_with_a_directory_prunes_only_the_former_file() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, library, variant) = warm(root.path())?;
    let path = cfg.photos_dir.join(PATH);
    let unrelated = variant.with_extension("webp.bak");
    disk::write(&unrelated, b"unrelated")?;
    disk::remove_file(&path)?;
    disk::create_dir(&path)?;
    disk::write(path.join("child.png"), TALL)?;
    disk::write(cfg.photos_dir.join("sibling.png"), TALL)?;
    let cache = files::root(&cfg.cache_dir)?;
    disk::set_permissions(&path, disk::Permissions::from_mode(0o000))?;
    let partial = Library::scan(&cfg, Some(&library), None)?;
    disk::set_permissions(&path, disk::Permissions::from_mode(0o700))?;
    let (_, saved) = read_index(&cache)?;
    assert!(saved.contains_key(PATH) && saved.contains_key("sibling.png"));
    assert_eq!(disk::read(&variant)?, SMALL);
    for previous in [Some(&partial), None] {
        let current = Library::scan(&cfg, previous, None)?;
        let (_, saved) = read_index(&cache)?;
        assert!(current.directories.contains_key(PATH));
        assert!(
            !saved.contains_key(PATH),
            "a confirmed directory must retire the former file"
        );
        assert!(saved.contains_key("film/tall.png/child.png"));
        assert!(saved.contains_key("sibling.png"));
        assert!(!variant.exists());
        assert_eq!(disk::read(&unrelated)?, b"unrelated");
    }
    // No gap where a scan could mistake the child for a simple deletion.
    let child = "film/tall.png/child.png";
    let mut index = read_index(&cache)?.1;
    let owned = put(&cfg.cache_dir, &mut index, child, 400, "webp", SMALL)?;
    disk::write(cfg.cache_dir.join(INDEX), serde_json::to_vec(&index)?)?;
    let current = Library::scan(&cfg, None, None)?;
    assert!(current.photos[child].variants[0].stamp.is_some());
    cache.lock()?;
    disk::rename(&path, root.path().join("old"))?;
    disk::write(&path, TALL)?;
    let pending = Library::scan(&cfg, Some(&current), None)?;
    assert!(read_index(&cache)?.1.contains_key(child) && owned.exists());
    cache.unlock()?;
    let restored = Library::scan(&cfg, Some(&pending), None)?;
    let saved = read_index(&cache)?.1;
    assert!(restored.photos.contains_key(PATH) && saved.contains_key(PATH));
    assert!(
        !saved.contains_key(child),
        "retire descendants of a verified regular file"
    );
    assert!(!owned.exists());
    assert_eq!(disk::read(unrelated)?, b"unrelated");
    Ok(())
}

#[test]
fn blocking_ancestor_must_be_a_regular_file_with_the_scanned_identity() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir()?;
    let (cfg, _, variant) = warm(root.path())?;
    let parent = cfg.photos_dir.join("film"); // no image extension
    let old = root.path().join("old");
    disk::rename(&parent, &old)?;
    symlink(&old, &parent)?;
    let cache = files::root(&cfg.cache_dir)?;
    let linked = Library::scan(&cfg, None, None)?;
    assert!(!linked.confirmed(PATH));
    assert!(read_index(&cache)?.1.contains_key(PATH) && variant.exists());
    disk::remove_file(&parent)?;
    disk::write(&parent, b"blocking file")?;
    assert!(
        !linked.confirmed(PATH),
        "ENOTDIR alone cannot authorize pruning"
    );
    cache.lock()?;
    let snapshot = Library::scan(&cfg, None, None)?;
    disk::rename(&parent, root.path().join("previous"))?;
    disk::write(&parent, b"blocking file")?;
    assert!(!snapshot.confirmed(PATH), "the file changed since the scan");
    disk::set_permissions(&parent, disk::Permissions::from_mode(0o000))?;
    cache.unlock()?;
    let _ = Library::scan(&cfg, None, None)?;
    assert!(read_index(&cache)?.1.contains_key(PATH) && variant.exists());
    disk::set_permissions(&parent, disk::Permissions::from_mode(0o600))?;
    let _ = Library::scan(&cfg, None, None)?;
    assert!(
        !read_index(&cache)?.1.contains_key(PATH),
        "a cold scan must clean up blocked descendants"
    );
    assert!(!variant.exists());
    Ok(())
}

#[test]
fn retirement_skips_links_replacements_unlisted_files_and_temps() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir()?;
    let (cfg, library, owned) = warm(root.path())?;
    let cache = &cfg.cache_dir;
    let mut records = library.photos;
    let link = put(cache, &mut records, PATH, 1200, "webp", LARGE)?;
    let shared = put(cache, &mut records, PATH, 1600, "webp", LARGE)?;
    let changed = put(cache, &mut records, PATH, 2000, "webp", LARGE)?;
    let staged = put(cache, &mut records.clone(), PATH, 2400, "webp", LARGE)?;
    let temp = cache.join(".manifest-1-123.tmp");
    disk::write(&temp, LARGE)?;
    disk::write(cache.join(INDEX), serde_json::to_vec(&records)?)?;
    disk::remove_file(&link)?;
    symlink(&staged, &link)?;
    disk::hard_link(&shared, root.path().join("another-owner"))?;
    disk::write(&changed, vec![0; LARGE.len()])?;
    disk::remove_file(cfg.photos_dir.join(PATH))?;
    let _ = Library::scan(&cfg, None, None)?;
    assert!(!owned.exists());
    assert!(link.is_symlink());
    assert_eq!(disk::read(changed)?, vec![0; LARGE.len()]);
    for keep in [shared, staged, temp] {
        assert_eq!(disk::read(keep)?, LARGE);
    }
    Ok(())
}

#[test]
fn rejected_files_are_no_longer_owned_after_a_source_change() -> io::Result<()> {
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
        assert_eq!(disk::read(variant)?, b"bad");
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
            copy_id: None,
            colour: Colour::Normal,
            id: String::new(),
            width,
            height,
            orientation: 1,
            viewer_exif: None,
            date_taken: None,
            captions: None,
            variants: vec![],
            download: None,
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

#[test]
fn only_associated_avif_mirrors_change_orientation_and_prevent_admission() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _, _) = warm(root.path())?;
    let name = "wide.avif";
    disk::write(cfg.photos_dir.join(name), AVIF)?;
    let mut library = Library::scan(&cfg, None, None)?;
    let fixture = include_bytes!("../../../tests/fixtures/turn.avif");
    let first = fixture
        .windows(4)
        .position(|tag| tag == b"irot")
        .expect("associated transform");
    for (w, axis, position, orientation) in [
        (400, 0, first, 4),
        (800, 1, first, 2),
        (1200, 0, first + 9, 1),
    ] {
        let mut bytes = fixture.to_vec();
        bytes[first + 4] = 0;
        bytes[position..position + 4].copy_from_slice(b"imir");
        bytes[position + 4] = axis;
        assert_eq!(
            metadata::dimensions(io::Cursor::new(&bytes))?,
            Some((32, 16, orientation))
        );
        put(&cfg.cache_dir, &mut library.photos, name, w, "avif", &bytes)?;
    }
    disk::write(
        cfg.cache_dir.join(INDEX),
        serde_json::to_vec(&library.photos)?,
    )?;
    let checked = Library::scan(&cfg, None, None)?;
    let variants = &checked.photos[name].variants;
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0].w, 1200);
    Ok(())
}

#[test]
fn webp_admission_requires_a_complete_static_payload() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _, _) = warm(root.path())?;
    let name = "wide.avif";
    disk::write(cfg.photos_dir.join(name), AVIF)?;
    let mut library = Library::scan(&cfg, None, None)?;
    let lossy = include_bytes!("../../../tests/fixtures/lossy.webp");
    let lossless = include_bytes!("../../../tests/fixtures/lossless.webp");
    let mut header = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x1f\0\0\x0f\0\0".to_vec();
    let mut extended = header.clone();
    extended.extend(&lossy[12..]);
    let len = u32::try_from(extended.len() - 8).expect("small RIFF");
    extended[4..8].copy_from_slice(&len.to_le_bytes());
    let truncated = extended[..header.len()].to_vec();
    for (w, bytes) in [
        (400, &header[..]),
        (800, &truncated),
        (1200, &lossy[..lossy.len() - 2]),
        (1600, &lossy[..]),
        (2000, &lossless[..]),
        (2400, &extended),
    ] {
        assert_eq!(
            imagesize::blob_size(bytes).expect("raw dimensions").width,
            32
        );
        put(&cfg.cache_dir, &mut library.photos, name, w, "webp", bytes)?;
    }
    disk::write(
        cfg.cache_dir.join(INDEX),
        serde_json::to_vec(&library.photos)?,
    )?;
    let checked = Library::scan(&cfg, None, None)?;
    assert_eq!(
        checked.photos[name]
            .variants
            .iter()
            .map(|v| v.w)
            .collect::<Vec<_>>(),
        [1600, 2000, 2400]
    );
    // Even rewriting both lengths cannot complete a cut-off bitstream.
    for data in [&lossy[..], &lossless[..]] {
        let mut short = data[..32].to_vec();
        short[4..8].copy_from_slice(&24_u32.to_le_bytes());
        short[16..20].copy_from_slice(&12_u32.to_le_bytes());
        for sample in [false, true] {
            assert!(super::super::webp::validate(&short, (32, 16), sample).is_none());
        }
    }
    header.extend_from_slice(&lossy[12..]);
    assert!(super::super::webp::validate(&header, (32, 16), true).is_none());
    Ok(())
}

#[test]
fn exhausted_orientation_search_cannot_authorize_cached_geometry() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _, _) = warm(root.path())?;
    let name = "crowded.webp";
    let source = include_bytes!("../../../tests/fixtures/rotated.webp");
    let mut bytes = source[..30].to_vec();
    bytes.extend(b"JUNK\0\0\0\0".repeat(metadata::MAX_CHUNKS));
    bytes.extend(&source[30..]);
    let len = u32::try_from(bytes.len() - 8).expect("small");
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    disk::write(cfg.photos_dir.join(name), bytes)?;
    let mut library = Library::scan(&cfg, None, None)?;
    let photo = library.photos.get_mut(name).expect("direct source");
    assert_eq!(photo.width, 0);
    // The cached entry claims raw geometry for this very source stamp.
    photo.width = 32;
    photo.height = 16;
    put(
        &cfg.cache_dir,
        &mut library.photos,
        name,
        400,
        "webp",
        include_bytes!("../../../tests/fixtures/lossy.webp"),
    )?;
    disk::write(
        cfg.cache_dir.join(INDEX),
        serde_json::to_vec(&library.photos)?,
    )?;
    let checked = Library::scan(&cfg, None, None)?;
    assert_eq!(checked.photos[name].variants.len(), 0);
    Ok(())
}

#[test]
fn legacy_names_alone_never_authorize_removal() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir()?;
    let (cfg, _) = crate::startup_at(&Env::empty(), root.path()).expect("config");
    disk::create_dir_all(&cfg.photos_dir)?;
    let cache = &cfg.cache_dir;
    disk::create_dir_all(cache.join("sub"))?;
    let legacy = format!("{}.webp", "a".repeat(32));
    let target = cache.join(&legacy);
    disk::write(&target, b"obsolete")?;
    let keep = [
        format!("sub/{legacy}"),
        format!("{}.webp", "b".repeat(31)),
        format!("{}.webp", "c".repeat(33)),
        format!("{}.webp", "A".repeat(32)),
        format!("{}.png", "e".repeat(32)),
        format!("{}.webp", "g".repeat(32)),
    ];
    for name in &keep {
        disk::write(cache.join(name), b"keep")?;
    }
    let link = cache.join(format!("{}.webp", "d".repeat(32)));
    symlink(&keep[0], &link)?;
    let folder = cache.join(format!("{}.webp", "f".repeat(32)));
    disk::create_dir(&folder)?;
    Library::scan(&cfg, None, None)?;
    assert_eq!(disk::read(&target)?, b"obsolete");
    assert!(link.is_symlink() && folder.is_dir());
    for name in &keep {
        assert_eq!(disk::read(cache.join(name))?, b"keep");
    }
    disk::write(&target, b"new")?;
    Library::scan(&cfg, None, None)?;
    assert_eq!(disk::read(target)?, b"new");
    assert!(read_disk(&files::root(cache)?)?.1.swept);
    Ok(())
}

#[test]
fn unpublished_and_outdated_encodes_never_enter_the_manifest() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, library, _) = warm(root.path())?;
    let cache = files::root(&cfg.cache_dir)?;
    let name = format!(
        "v3-{}-2000.webp",
        source_key(PATH, library.photos[PATH].source)
    );
    let path = cfg.cache_dir.join(name);
    assert!(atomic_write(&cache, LARGE, |_| Err(io::ErrorKind::Interrupted.into())).is_err());
    assert!(!path.exists());
    disk::write(&path, b"orphan")?;
    let restarted = Library::scan(&cfg, None, None)?;
    assert_eq!(restarted.photos[PATH].variants.len(), 1);
    publish(&library, PATH, 2000, "webp", LARGE)?;
    let ready = Library::scan(&cfg, None, None)?;
    assert_eq!(ready.photos[PATH].variants.len(), 2);
    assert_eq!(disk::read(&path)?, LARGE);
    let stamp = Stamp::read(&File::open(&path)?)?;
    publish(&library, PATH, 2000, "webp", SMALL)?;
    assert_eq!(Stamp::read(&File::open(path)?)?, stamp);
    disk::write(cfg.photos_dir.join(PATH), b"replacement")?;
    publish(&library, PATH, 800, "webp", SMALL)?;
    assert_eq!(read_index(&cache)?.1[PATH].variants.len(), 2);
    Ok(())
}

#[test]
fn overlapping_cache_cannot_sweep_originals() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (mut cfg, _) = crate::startup_at(&Env::empty(), root.path()).expect("config");
    cfg.cache_dir = cfg.photos_dir.join("film");
    disk::create_dir_all(&cfg.cache_dir)?;
    let original = cfg.cache_dir.join(format!("{}.webp", "a".repeat(32)));
    disk::write(&original, SMALL)?;
    let library = Library::scan(&cfg, None, None)?;
    assert!(!library.cache_ready());
    assert_eq!(disk::read(original)?, SMALL);
    Ok(())
}

#[test]
fn cache_alias_cannot_sweep_a_discovered_directory() -> io::Result<()> {
    for folder in ["", "featured", "nested/film"] {
        let root = tempfile::tempdir()?;
        let (cfg, _) = crate::startup_at(&Env::empty(), root.path()).expect("config");
        let dir = cfg.photos_dir.join(folder);
        disk::create_dir_all(&dir)?;
        let name = format!("{}.webp", "f".repeat(32));
        disk::write(dir.join(&name), SMALL)?;
        let mut library = Library::scan(&cfg, None, None)?;
        // Present the same directory under an unrelated absolute path,
        // without requiring permission to create bind mounts in CI.
        disk::rename(&dir, root.path().join("alias"))?;
        disk::create_dir_all(&dir)?;
        library.cache = root.path().join("alias");
        let photos = DirectoryId::read(&files::root(&cfg.photos_dir)?)?;
        let result = library.reconcile(None, photos, true, None);
        assert_eq!(disk::read(library.cache.join(name))?, SMALL);
        assert!(!library.cache.join(INDEX).exists());
        assert!(result.is_err());
    }
    Ok(())
}

#[test]
fn cache_alias_cannot_receive_an_in_flight_variant() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, library, _) = warm(root.path())?;
    let saved = disk::read(cfg.cache_dir.join(INDEX))?;
    disk::rename(&cfg.cache_dir, root.path().join("old-cache"))?;
    disk::create_dir(&cfg.cache_dir)?;
    disk::write(cfg.cache_dir.join(INDEX), &saved)?;
    let name = format!(
        "v3-{}-2000.webp",
        source_key(PATH, library.photos[PATH].source)
    );
    let original = cfg.cache_dir.join(name);
    disk::write(&original, SMALL)?;
    let _ = publish(&library, PATH, 2000, "webp", LARGE);
    assert_eq!(disk::read(original)?.len(), SMALL.len());
    assert_eq!(disk::read(cfg.cache_dir.join(INDEX))?, saved);
    Ok(())
}

#[test]
fn incomplete_inventory_defers_new_and_replaced_caches_until_recovery() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _) = crate::startup_at(&Env::empty(), root.path()).expect("config");
    let events = cfg.photos_dir.join("events");
    disk::create_dir_all(events.join("featured"))?;
    disk::write(cfg.photos_dir.join("sibling.png"), TALL)?;
    disk::set_permissions(&events, disk::Permissions::from_mode(0o100))?;
    let partial = Library::scan(&cfg, None, None)?;
    assert!(partial.photos.contains_key("sibling.png"));
    assert!(!partial.cache_ready());
    assert!(!cfg.cache_dir.exists());

    disk::set_permissions(&events, disk::Permissions::from_mode(0o700))?;
    let verified = Library::scan(&cfg, Some(&partial), None)?;
    assert!(verified.cache_ready());
    disk::rename(&cfg.cache_dir, root.path().join("old-cache"))?;
    // An unrelated mount path cannot establish that this is a distinct
    // directory while a subtree is hidden. Even a prior approval is stale.
    disk::create_dir(&cfg.cache_dir)?;
    let original = cfg.cache_dir.join(format!("{}.webp", "f".repeat(32)));
    disk::write(&original, SMALL)?;
    disk::set_permissions(&events, disk::Permissions::from_mode(0o100))?;
    let blocked = Library::scan(&cfg, Some(&verified), None)?;
    disk::set_permissions(&events, disk::Permissions::from_mode(0o700))?;
    assert!(!blocked.cache_ready());
    assert_eq!(disk::read(&original)?, SMALL);
    assert!(!cfg.cache_dir.join(INDEX).exists());
    assert!(publish(&blocked, "sibling.png", 400, "webp", SMALL).is_err());

    let recovered = Library::scan(&cfg, Some(&blocked), None)?;
    assert!(recovered.cache_ready());
    assert_eq!(disk::read(original)?, SMALL);
    assert!(cfg.cache_dir.join(INDEX).is_file());
    Ok(())
}

#[test]
fn unreadable_regular_photo_does_not_block_initial_cache_verification() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (cfg, _) = crate::startup_at(&Env::empty(), root.path()).expect("config");
    disk::create_dir_all(&cfg.photos_dir)?;
    let bad = cfg.photos_dir.join("unreadable.png");
    disk::write(&bad, TALL)?;
    disk::set_permissions(&bad, disk::Permissions::from_mode(0o000))?;
    disk::write(cfg.photos_dir.join("sibling.png"), TALL)?;
    let library = Library::scan(&cfg, None, None)?;
    assert!(library.cache_ready());
    assert!(
        read_index(&files::root(&cfg.cache_dir)?)?
            .1
            .contains_key("sibling.png")
    );
    Ok(())
}
