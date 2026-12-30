use super::{tests::png, *};
use crate::{AppState, Env, photos::jxl, router_with, startup_at};
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use image::Rgba;
use std::fs;
use tower::ServiceExt;

const PATH: &str = "featured/sky.png";

#[test]
fn jxl_output_preserves_rgba_across_groups_and_skips_single_pixel_sides() -> io::Result<()> {
    let image = RgbaImage::from_fn(513, 259, |x, y| {
        Rgba([
            x.to_le_bytes()[0],
            y.to_le_bytes()[0],
            127,
            (x + y).to_le_bytes()[0],
        ])
    });
    let bytes = encode(&image, "jxl")?;
    assert_eq!(jxl::decode(&bytes, Some((513, 259, 1)), 32 << 20)?, image);
    let thin = tests::fixture(4000, 2, 1);
    assert!(eligible(PATH, &thin, 400, "webp", false));
    assert!(!eligible(PATH, &thin, 400, "jxl", false));
    let small = tests::fixture(40, 20, 1);
    assert!(!eligible(PATH, &small, 400, "webp", false));
    assert!(eligible(PATH, &small, 400, "webp", true));
    for selected in [false, true] {
        assert!(!eligible(PATH, &small, 400, "jxl", selected));
        assert!(!eligible(PATH, &small, 400, "avif", selected));
    }
    Ok(())
}

#[test]
fn jxl_output_toggle_preserves_fallbacks_and_retires_owned_files() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (mut cfg, _) = startup_at(&Env::empty(), root.path()).expect("config");
    fs::create_dir_all(cfg.photos_dir.join("featured"))?;
    let input = cfg.photos_dir.join(PATH);
    fs::write(&input, png(&RgbaImage::new(500, 20)))?;
    let mut queue = Pipeline::new(1);
    queue.reconcile(Arc::new(Library::scan(&cfg, None, None)?), false);
    assert_eq!(queue.pending.len(), 2);
    for job in queue.pending.drain(..) {
        job.run(&queue.library)?;
    }
    cfg.jxl_output = true;
    let enabled = Arc::new(Library::scan(&cfg, None, None)?);
    let fallback = &enabled.photos[PATH].variants;
    assert_eq!(fallback.len(), 2);
    queue.reconcile(enabled.clone(), false);
    assert_eq!(queue.progress.variants_required, 4);
    assert_eq!(queue.progress.variants_ready, 2);
    let first = queue.pending.pop_front().expect("first");
    assert_eq!((first.format, first.w), ("jxl", 400));
    first.run(&enabled)?;
    let last = queue.pending.pop_front().expect("last");
    assert_eq!((last.format, last.w), ("jxl", 800));
    last.run(&enabled)?;
    let warm = Arc::new(Library::scan(&cfg, None, None)?);
    queue.reconcile(warm.clone(), false);
    assert_eq!(queue.progress.processed, 1);
    assert_eq!(queue.progress.variants_ready, 4);
    let variants = &warm.photos[PATH].variants;
    let usage = CacheUsage::verified(&warm);
    assert_eq!(usage.files, 4);
    assert_eq!(usage.bytes, variants.iter().map(|v| v.bytes).sum::<u64>());
    let output = cfg.cache_dir.join(&variants[2].file);
    let other = cfg.cache_dir.join(&variants[3].file);
    fs::write(&other, b"unrelated replacement")?;
    cfg.jxl_output = false;
    let lock = fs::File::open(&cfg.cache_dir)?;
    lock.lock()?;
    let busy = Library::scan(&cfg, Some(&warm), None)?;
    assert!(!busy.cache_ready());
    assert_eq!(busy.photos[PATH].variants, *fallback);
    assert!(output.exists());
    drop(lock);
    let disabled = Arc::new(Library::scan(&cfg, Some(&warm), None)?);
    queue.reconcile(disabled.clone(), false);
    assert_eq!(queue.progress.variants_required, 2);
    assert_eq!(queue.progress.variants_ready, 2);
    assert_eq!(disabled.photos[PATH].variants, *fallback);
    assert_eq!(
        CacheUsage::verified(&disabled),
        CacheUsage::verified(&enabled)
    );
    first.run(&enabled)?;
    assert!(
        !output.exists(),
        "a late worker resurrected the retired copy"
    );
    assert_eq!(fs::read(&other)?, b"unrelated replacement");
    cfg.jxl_output = true;
    let resumed = Arc::new(Library::scan(&cfg, None, None)?);
    queue.reconcile(resumed.clone(), false);
    assert_eq!(queue.pending.len(), 2);
    first.run(&resumed)?;
    assert!(output.exists());
    fs::remove_file(input)?;
    Library::scan(&cfg, None, None)?;
    assert!(!output.exists());
    Ok(())
}

#[test]
fn jxl_output_admission_requires_decodable_pixels_at_the_expected_size() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("JXL_OUTPUT", "true");
    let (cfg, _) = startup_at(&env, root.path()).expect("config");
    fs::create_dir_all(cfg.photos_dir.join("featured"))?;
    fs::write(cfg.photos_dir.join(PATH), png(&RgbaImage::new(800, 32)))?;
    let library = Library::scan(&cfg, None, None)?;
    let mut truncated = jxl_tests::blue(400, 16);
    truncated.pop();
    for bytes in [
        truncated,
        jxl_tests::blue(400, 17),
        jxl_tests::private_blue(),
    ] {
        manifest::publish(&library, PATH, 400, "jxl", &bytes)?;
        let checked = Library::scan(&cfg, None, None)?;
        assert_eq!(checked.photos[PATH].variants, []);
    }
    Ok(())
}

#[tokio::test]
async fn jxl_output_routes_follow_protection_and_preserve_typed_fallbacks() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("JXL_OUTPUT", "true")
        .set("GALLERIES", "featured")
        .set("WATERMARK_POSITION", "center")
        .set("WATERMARK_OPACITY", "100");
    let source = png(&RgbaImage::from_pixel(500, 40, Rgba([0, 0, 255, 153])));
    fs::create_dir_all(root.path().join("photos/featured"))?;
    fs::write(root.path().join("photos").join(PATH), &source)?;
    let mut previous = None;
    for mode in ["false", "true", "unmarked"] {
        if mode == "true" {
            fs::create_dir_all(root.path().join("config"))?;
            fs::write(
                root.path().join("config/watermark.png"),
                png(&RgbaImage::from_pixel(10, 10, Rgba([255, 0, 0, 255]))),
            )?;
        }
        env.set("PROTECT_ORIGINALS", mode);
        let (cfg, content) = startup_at(&env, root.path()).expect("config");
        let mut queue = Pipeline::new(1);
        queue.reconcile(Arc::new(Library::scan(&cfg, None, None)?), false);
        assert_eq!(queue.progress.variants_ready, 0);
        if let Some(old) = previous.take() {
            assert!(!cfg.cache_dir.join(old).exists());
        }
        for job in queue.pending.drain(..) {
            job.run(&queue.library)?;
        }
        let checked = Arc::new(Library::scan(&cfg, None, None)?);
        let variant = checked.photos[PATH]
            .variants
            .iter()
            .find(|v| v.w == 800 && v.format == "jxl")
            .expect("full-size JXL");
        previous = Some(variant.file.clone());
        let app = router_with(AppState::new(&cfg, content, 2026)?);
        let request = |uri: &str| {
            app.clone().oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
        };
        let page = request("/").await.expect("page");
        let html = to_bytes(page.into_body(), 2 << 20).await.expect("html");
        let html = String::from_utf8_lossy(&html);
        let (_, rest) = html
            .split_once("<source type=\"image/jxl\"")
            .expect("JPEG XL source");
        let (set, rest) = rest
            .split_once("<source type=\"image/avif\"")
            .expect("AVIF");
        assert!(set.contains("format=jxl") && set.contains(" 500w") && !set.contains("?original"));
        assert!(rest.contains("<source type=\"image/webp\""));
        assert!(html.contains("--detail:image-set("));
        let url = format!("/images/{PATH}?w=800&format=jxl&hash={}", variant.hash);
        let response = request(&url).await.expect("copy");
        assert_eq!(response.headers()["content-type"], "image/jxl");
        assert!(
            response.headers()["cache-control"]
                .to_str()
                .expect("cache")
                .contains("immutable")
        );
        let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("body");
        let image = jxl::decode(&bytes, Some((500, 40, 1)), 16 << 20)?;
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 153]);
        assert_eq!(image.get_pixel(250, 20)[0] == 255, mode == "true");
        let plain = request(&format!("/images/{PATH}?w=800"))
            .await
            .expect("plain");
        assert_ne!(plain.headers()["content-type"], "image/jxl");
        let zoom = request(&format!("/images/{PATH}?original"))
            .await
            .expect("zoom");
        assert_eq!(
            zoom.headers()["content-type"],
            if mode == "false" {
                "image/png"
            } else {
                "image/webp"
            }
        );
        if mode == "unmarked" {
            fs::remove_file(cfg.cache_dir.join(&variant.file))?;
            let backup = request(&url).await.expect("missing JPEG XL");
            assert_eq!(backup.headers()["content-type"], "image/webp");
            assert_eq!(backup.headers()["cache-control"], "no-store");
            fs::write(cfg.photos_dir.join(PATH), &source)?;
            assert_eq!(
                request(&url).await.expect("stale").status(),
                StatusCode::NOT_FOUND
            );
        }
    }
    Ok(())
}
