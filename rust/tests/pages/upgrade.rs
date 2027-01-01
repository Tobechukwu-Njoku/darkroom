//! Start today's server state directly on a v2.0.0 site, before any current encoder runs.
use super::get;
use axum::{Router, body::Bytes};
use darkroom::{AppState, config::Config, dotenv, jsenv::Env, router_with, startup_at};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io, os::unix::fs::MetadataExt, path::Path, time::Duration};

const INPUTS: &[(&str, &[u8])] = &[
    (".env", include_bytes!("../fixtures/v2.0.0/site.env")),
    (
        "config/content.json",
        include_bytes!("../fixtures/v2.0.0/content.json"),
    ),
    (
        "config/appearance.json",
        include_bytes!("../fixtures/v2.0.0/appearance.json"),
    ),
    (
        "config/downloads.json",
        include_bytes!("../fixtures/v2.0.0/downloads.json"),
    ),
    (
        "photos/film/coast.jpg",
        include_bytes!("../fixtures/wide.jpeg"),
    ),
];
const PHOTO: &str = "film/coast.jpg";
const IMAGE: &str = "/images/film/coast.jpg";

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Bytes::copy_from_slice(&Sha256::digest(bytes)))
}

struct Release {
    id: String,
    copies: BTreeMap<String, Vec<u8>>,
}

// v2.0.0 binds filenames and public links to the original's filesystem identity.
// Rebind just that identity using the release's algorithm, independent of today's writer.
fn restore(root: &Path, missing_webp: bool) -> io::Result<Release> {
    for (path, bytes) in INPUTS {
        let file = root.join(path);
        fs::create_dir_all(file.parent().expect("site directory"))?;
        fs::write(file, bytes)?;
    }
    let cache = root.join("cache");
    fs::create_dir(&cache)?;
    let original = root.join("photos").join(PHOTO);
    let meta = original.metadata()?;
    let mut manifest: Value =
        serde_json::from_str(include_str!("../fixtures/v2.0.0/manifest.json"))?;
    let source = &mut manifest[PHOTO]["source"];
    assert_eq!(source["size"], meta.len());
    source["mtime"] = json!([meta.mtime(), meta.mtime_nsec()]);
    source["ctime"] = json!([meta.ctime(), meta.ctime_nsec()]);
    source["dev"] = meta.dev().into();
    source["ino"] = meta.ino().into();
    let key = hash(&serde_json::to_vec(&("v3", PHOTO, source))?);
    let key = hash(&serde_json::to_vec(&(key, "unmarked-v1"))?);
    let copies: BTreeMap<String, Vec<u8>> =
        serde_json::from_str(include_str!("../fixtures/v2.0.0/copies.json"))?;
    for (format, bytes) in &copies {
        if !(missing_webp && format == "webp") {
            fs::write(cache.join(format!("v3-{key}-400.{format}")), bytes)?;
        }
    }
    fs::write(
        cache.join("manifest.json"),
        manifest.to_string().replace("KEY", &key),
    )?;

    let mut id = Sha256::new();
    id.update(meta.dev().to_le_bytes());
    id.update(meta.ino().to_le_bytes());
    id.update(fs::read(original)?);
    let id = format!("{:x}", Bytes::copy_from_slice(&id.finalize()[..16]));
    Ok(Release { id, copies })
}

fn start(root: &Path) -> io::Result<(Config, AppState)> {
    let mut env = Env::empty();
    env.set("CACHE_DIR", root.join("cache").to_string_lossy());
    dotenv::merge_file(&mut env, &root.join(".env"))?;
    let (cfg, model) = startup_at(&env, root).expect("v2.0.0 settings");
    let state = AppState::new(&cfg, model, 2027)?;
    Ok((cfg, state))
}

async fn check_site(root: &Path, app: &Router, id: &str) -> io::Result<()> {
    let health = get(app, "/healthz").await;
    assert_eq!(health.code, 200);
    assert_eq!(health.text(), "ok\n");
    let key = format!("film.photo-{id}");
    let share = format!("/photo/{key}");
    let download = format!("/download/web/{key}");
    let display = get(app, IMAGE).await;
    assert_eq!(display.code, 200);
    assert_eq!(display.headers["content-type"], "image/webp");
    let pixels = image::load_from_memory_with_format(&display.body, image::ImageFormat::WebP)
        .expect("decodable protected WebP");
    assert_eq!((pixels.width(), pixels.height()), (32, 16));
    for path in ["/film", &share] {
        let page = get(app, path).await;
        assert_eq!(page.code, 200, "{path}");
        for fragment in [
            "Seaward Studio",
            "Coastal Studies",
            r##"name="theme-color" content="#05111d""##,
            r#"class="viewer""#,
            &format!(r#"href="{share}#photo-{id}""#),
            &format!(r#"href="{download}""#),
        ] {
            assert!(page.text().contains(fragment), "{path} missing {fragment}");
        }
        let src = page
            .text()
            .split_once(&format!(r#"id="photo-{id}""#))
            .expect("viewer shot")
            .1
            .split_once(r#" src=""#)
            .expect("viewer image")
            .1
            .split_once('"')
            .expect("end of src")
            .0
            .replace("&amp;", "&");
        let image = get(app, &src).await;
        assert_eq!(image.code, 200, "{src}");
        assert_eq!(image.body, display.body, "{src}");
    }
    assert_eq!(
        get(app, &format!("/download/original/{key}")).await.code,
        404
    );
    for path in [&format!("{IMAGE}?original"), &download] {
        let reply = get(app, path).await;
        assert_eq!(reply.code, 200, "{path}");
        assert_eq!(reply.body, display.body, "{path}");
    }
    for (path, bytes) in INPUTS {
        assert_eq!(fs::read(root.join(path))?, *bytes, "{path} changed");
    }
    Ok(())
}

#[tokio::test]
async fn reuses_v2_cache_and_keeps_published_links() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let release = restore(root.path(), false)?;
    let (_, state) = start(root.path())?;
    let app = router_with(state);
    // No watcher or encoder. Each response must come from the released cache.
    for (format, bytes) in &release.copies {
        let url = format!(
            "{IMAGE}?w=400&format={format}&hash={}&photo={}",
            hash(bytes),
            release.id
        );
        let reply = get(&app, &url).await;
        assert_eq!(reply.code, 200);
        assert_eq!(reply.body, *bytes, "{format}");
        assert_eq!(
            reply.headers["cache-control"],
            "public, max-age=31536000, immutable"
        );
    }
    check_site(root.path(), &app, &release.id).await
}

#[tokio::test]
async fn incomplete_v2_cache_protects_original_until_webp_is_rebuilt() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let release = restore(root.path(), true)?;
    let (cfg, state) = start(root.path())?;
    let app = router_with(state.clone());
    let key = format!("film.photo-{}", release.id);
    for path in [
        IMAGE,
        &format!("{IMAGE}?original"),
        &format!("/photo/{key}"),
        &format!("/download/original/{key}"),
        &format!("/download/web/{key}"),
    ] {
        assert_eq!(get(&app, path).await.code, 404, "{path}");
    }
    let watch = tokio::spawn(state.watch(cfg)?);
    tokio::time::timeout(Duration::from_secs(30), async {
        while get(&app, IMAGE).await.code == 404 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("background WebP regeneration");
    watch.abort();
    let _ = watch.await;
    check_site(root.path(), &app, &release.id).await?;
    // Regeneration must persist across a subsequent restart without a worker.
    let (_, restarted) = start(root.path())?;
    check_site(root.path(), &router_with(restarted), &release.id).await
}
