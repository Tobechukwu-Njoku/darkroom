use super::{
    tests::{png, profiled_png},
    *,
};
use crate::{
    AppState, Env,
    photos::{Position, Watermark},
    router_with, startup_at,
};
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode},
};
use image::Rgba;
use std::fs;
use tower::ServiceExt;

const PATH: &str = "featured/sky.png";
const URL: &str = "/images/featured/sky.png";

fn solid(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    png(&RgbaImage::from_pixel(w, h, Rgba(color)))
}

#[test]
fn placement_respects_aspect_ratio_alpha_and_opacity() -> io::Result<()> {
    use Position::{BottomLeft, BottomRight, Center, TopLeft, TopRight};
    let bytes = solid(40, 20, [255, 0, 0, 128]);
    for (position, x, y) in [
        (TopLeft, 3, 3),
        (TopRight, 77, 3),
        (BottomLeft, 3, 187),
        (BottomRight, 77, 187),
        (Center, 40, 95),
    ] {
        let mut image = RgbaImage::from_pixel(100, 200, Rgba([0, 0, 0, 255]));
        Watermark::new(&bytes, position, 20, 50, true)?.apply(&mut image)?;
        for (i, j, pixel) in image.enumerate_pixels() {
            let marked = (x..x + 20).contains(&i) && (y..y + 10).contains(&j);
            assert!(pixel[0].abs_diff(if marked { 64 } else { 0 }) <= 1);
            assert_eq!(pixel[3], 255);
        }
    }
    Ok(())
}

async fn get(app: &Router, uri: &str, status: StatusCode) -> Bytes {
    let req = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    let response = app.clone().oneshot(req).await.expect("router");
    assert_eq!(response.status(), status, "{uri}");
    to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .expect("body")
}

fn job(library: &Library, path: &str, w: u32, format: &'static str) -> Job {
    Job {
        path: path.into(),
        source: library.photos[path].source,
        w,
        format,
    }
}

fn check_mark(bytes: &[u8], width: u32) {
    let image = image::load_from_memory(bytes)
        .expect("marked WebP")
        .into_rgba8();
    assert_eq!(image.width(), width);
    let pixel = image.get_pixel(width / 2, image.height() / 2);
    assert!(pixel[0] > 180 && pixel[2] < 60, "{pixel:?}");
    assert!(image.get_pixel(0, 0)[2] > 180);
}

fn check_unmarked(bytes: &[u8], size: (u32, u32)) {
    let image = image::load_from_memory(bytes).expect("WebP").into_rgba8();
    assert_eq!(image.dimensions(), size);
    let pixel = image.get_pixel(size.0 / 2, size.1 / 2);
    assert!(pixel[2] > 180 && pixel[0] < 60, "{pixel:?}");
}

#[tokio::test]
async fn downloads_never_offer_a_cached_public_original_as_a_web_copy() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("DOWNLOADS", "true").set("GALLERIES", "featured");
    let (cfg, content) = startup_at(&env, dir.path()).expect("config");
    fs::create_dir_all(&cfg.config_dir)?;
    fs::write(
        cfg.config_dir.join("downloads.json"),
        r#"[{"gallery":"featured","default":"web"}]"#,
    )?;
    fs::create_dir_all(cfg.photos_dir.join("featured"))?;
    let path = "featured/small.webp";
    let bytes = include_bytes!("../../../tests/fixtures/lossy.webp");
    fs::write(cfg.photos_dir.join(path), bytes)?;
    let library = Library::scan(&cfg, None, None)?;
    manifest::publish(&library, path, 400, "webp", bytes)?;
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let url = format!("/download/web/featured.photo-{}", library.photos[path].id);
    get(&app, &url, StatusCode::NOT_FOUND).await;
    let page = String::from_utf8(get(&app, "/", StatusCode::OK).await.to_vec()).expect("HTML");
    assert!(page.contains("small.webp?w=400"));
    assert!(!page.contains("class=\"download\""));
    Ok(())
}

#[tokio::test]
async fn downloads_use_only_verified_web_copies_in_every_protection_mode() -> io::Result<()> {
    for (mode, watermark, choice) in [
        ("true", true, "original"),
        ("unmarked", false, "original"),
        ("false", true, "original"),
        ("false", false, "web"),
    ] {
        let dir = tempfile::tempdir()?;
        let config = dir.path().join("config");
        fs::create_dir(&config)?;
        fs::write(
            config.join("downloads.json"),
            format!(
                r#"[{{"gallery":"featured","photos":[{{"file":"sky.png","mode":"{choice}"}}]}}]"#
            ),
        )?;
        if watermark {
            fs::write(config.join("watermark.png"), solid(8, 8, [255, 0, 0, 255]))?;
        }
        let mut env = Env::empty();
        env.set("DOWNLOADS", "true")
            .set("JXL_OUTPUT", "true")
            .set("GALLERIES", "featured")
            .set("PROTECT_ORIGINALS", mode)
            .set("WATERMARK_POSITION", "center")
            .set("WATERMARK_OPACITY", "100");
        let (cfg, content) = startup_at(&env, dir.path()).expect("config");
        fs::create_dir_all(cfg.photos_dir.join("featured"))?;
        let original = solid(200, 120, [0, 0, 255, 255]);
        fs::write(cfg.photos_dir.join(PATH), &original)?;
        let state = AppState::new(&cfg, content.clone(), 2026)?;
        let app = router_with(state.clone());
        let library = Library::scan(&cfg, None, None)?;
        let id = &library.photos[PATH].id;
        let url = format!("/download/web/featured.photo-{id}");
        get(&app, &url, StatusCode::NOT_FOUND).await;
        if watermark || mode == "unmarked" {
            job(&library, PATH, 400, "jxl").run(&library)?;
            state.refresh(&cfg, content.clone(), 2026)?;
            let jxl = get(&app, &format!("{URL}?w=400&format=jxl"), StatusCode::OK).await;
            assert!(jxl.starts_with(&[0xff, 0x0a]));
            get(&app, &url, StatusCode::NOT_FOUND).await;
        }
        job(&library, PATH, 400, "webp").run(&library)?;
        state.refresh(&cfg, content.clone(), 2026)?;
        let html = String::from_utf8(get(&app, "/", StatusCode::OK).await.to_vec()).expect("page");
        assert!(html.contains(&format!("href=\"{url}\" download")));
        assert!(!html.contains("/download/original/"));
        get(
            &app,
            &url.replace("/web/", "/original/"),
            StatusCode::NOT_FOUND,
        )
        .await;
        let copy = get(
            &app,
            &format!("{url}?original&w=3840&format=png"),
            StatusCode::OK,
        )
        .await;
        assert_ne!(copy, original);
        assert_eq!(
            get(&app, &format!("{url}?format=jxl"), StatusCode::OK).await,
            copy
        );
        if watermark {
            check_mark(&copy, 200);
        } else {
            check_unmarked(&copy, (200, 120));
        }
        if mode == "false" {
            assert_eq!(
                get(&app, &format!("{URL}?original"), StatusCode::OK).await,
                original
            );
        }
        let warm = Library::scan(&cfg, None, None)?;
        let variant = cfg
            .cache_dir
            .join(&warm.photos[PATH].web_copy().expect("copy").file);
        fs::write(&variant, &original)?;
        get(&app, &url, StatusCode::NOT_FOUND).await;
        fs::remove_file(&variant)?;
        get(&app, &url, StatusCode::NOT_FOUND).await;
        state.refresh(&cfg, content, 2026)?;
        get(&app, &url, StatusCode::NOT_FOUND).await;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires Node, Playwright and its browsers"]
async fn protected_viewer_preview_browsers() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("GALLERIES", "urban,film,fauna")
        .set("PROTECT_ORIGINALS", "true")
        .set("WATERMARK_POSITION", "center")
        .set("WATERMARK_OPACITY", "100");
    fs::create_dir(dir.path().join("config"))?;
    fs::write(
        dir.path().join("config/watermark.png"),
        solid(32, 12, [255, 0, 0, 255]),
    )?;
    let (cfg, content) = startup_at(&env, dir.path()).expect("config");
    fs::create_dir_all(cfg.photos_dir.join("urban"))?;
    let photos = [
        ("urban/1.png", [0, 0, 255, 255]),
        ("urban/2.png", [0, 255, 0, 255]),
    ];
    for (path, color) in photos {
        fs::write(cfg.photos_dir.join(path), solid(1000, 800, color))?;
    }
    // Exercise several screens of thumbnails and the single-photo exception.
    let blue = solid(440, 330, [0, 0, 255, 255]);
    for (gallery, count) in [("film", 48), ("fauna", 1)] {
        let folder = cfg.photos_dir.join(gallery);
        fs::create_dir_all(&folder)?;
        for n in 1..=count {
            fs::write(folder.join(format!("{n}.png")), &blue)?;
        }
    }
    let library = Library::scan(&cfg, None, None)?;
    for path in library.photos.keys().filter(|p| !p.starts_with("urban/")) {
        job(&library, path, 400, "webp").run(&library)?;
    }
    job(&library, "fauna/1.png", DETAIL, "webp").run(&library)?;
    for (path, _) in photos {
        for width in [400, 800] {
            job(&library, path, width, "webp").run(&library)?;
        }
    }
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let status = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .args(["tests/progressive.cjs", &url])
            .status()
    })
    .await?;
    server.abort();
    assert!(status?.success());
    Ok(())
}

#[tokio::test]
async fn avif_publication_requires_a_verified_responsive_webp() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = "featured/sea #1.AVIF";
    let url = "/images/featured/sea%20%231.AVIF";
    let mut env = Env::empty();
    env.set("GALLERIES", "featured")
        .set("HOME_PAGE", "covers")
        .set("ABOUT_PHOTO", path)
        .set("MULTILINGUAL", "true")
        .set("PUBLIC_URL", "https://photos.example");
    fs::create_dir_all(dir.path().join("photos/featured"))?;
    fs::create_dir(dir.path().join("config"))?;
    fs::write(
        dir.path().join("config/content.json"),
        r#"{"categories":[{"id":"featured","layout":"film","title":"Sea","photos":[
            {"src":"images/featured/sea%20%231.AVIF?original#top","w":1,"h":1}
        ]},{"id":"film","layout":"film","title":"Film","photos":[]}]}"#,
    )?;
    let bytes = include_bytes!("../../../tests/fixtures/wide.avif");
    fs::write(dir.path().join("photos").join(path), bytes)?;
    let (cfg, content) = startup_at(&env, dir.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let mut queue = Pipeline::new(1);
    queue.reconcile(Arc::new(Library::scan(&cfg, None, None)?), false);
    assert_eq!(queue.pending.len(), 2, "one full-size copy per format");
    let id = &queue.library.photos[path].id;
    let key = format!("featured.photo-{id}");
    let share = format!("/photo/{key}");
    let contact = format!("/contact?photo={key}");
    let routes = [
        "/",
        "/featured",
        "/about",
        "/sitemap",
        "/sitemap.xml",
        &contact,
    ];
    // Even a valid AVIF candidate alone cannot make a usable picture.
    queue
        .pending
        .pop_back()
        .expect("AVIF")
        .run(&queue.library)?;
    state.refresh(&cfg, content.clone(), 2026)?;
    for route in routes {
        let body = get(&app, route, StatusCode::OK).await;
        assert!(!String::from_utf8_lossy(&body).contains(url), "{route}");
    }
    get(&app, &share, StatusCode::NOT_FOUND).await;
    let original = format!("{url}?original&photo={id}");
    assert_eq!(get(&app, &original, StatusCode::OK).await, bytes.as_slice());
    let task = queue.pending.pop_front().expect("WebP");
    task.run(&queue.library)?;
    state.refresh(&cfg, content.clone(), 2026)?;
    let warm = Library::scan(&cfg, None, None)?;
    let webp = &warm.photos[path].variants[0];
    assert_eq!(webp.format, "webp");
    let display = format!("{url}?w=400&format=webp&hash={}&photo={id}", webp.hash);
    let escaped = display.replace('&', "&amp;");
    for route in routes.into_iter().chain([share.as_str()]) {
        let body = get(&app, route, StatusCode::OK).await;
        let page = String::from_utf8_lossy(&body);
        assert!(!page.contains(&format!("{url}?original")), "{route}");
        if route != "/sitemap.xml" {
            assert!(page.contains(&format!("src=\"{escaped}\"")), "{route}");
        }
        if matches!(route, "/" | "/featured") || route == share {
            for tag in ["og:image", "twitter:image"] {
                let expected = format!("{tag}\" content=\"https://photos.example{escaped}");
                assert!(page.contains(&expected), "{route}");
            }
        }
        assert!(page.contains(&escaped), "{route}");
    }
    check_translated_avif(&app, &key, &escaped).await;
    let copy = get(&app, &display, StatusCode::OK).await;
    assert_eq!(
        image::guess_format(&copy).expect("format"),
        image::ImageFormat::WebP
    );
    assert_eq!(get(&app, url, StatusCode::OK).await, bytes.as_slice());
    fs::remove_file(cfg.cache_dir.join(&webp.file))?;
    get(&app, &display, StatusCode::NOT_FOUND).await;
    state.refresh(&cfg, content, 2026)?;
    get(&app, &share, StatusCode::NOT_FOUND).await;
    assert_eq!(get(&app, &original, StatusCode::OK).await, bytes.as_slice());
    Ok(())
}

async fn check_translated_avif(app: &Router, key: &str, escaped: &str) {
    let share = format!("/photo/{key}?lang=fr");
    let contact = format!("/contact?photo={key}&lang=fr");
    for (route, expected) in [
        ("/?lang=fr", "href=\"/featured?lang=fr\""),
        ("/about?lang=fr", "alt=\"Portrait de l’artiste\""),
        ("/featured?lang=fr", share.as_str()),
        (&share, "href=\"/contact?photo="),
        (&contact, "href=\"/featured?lang=fr#photo-"),
    ] {
        let body = get(app, route, StatusCode::OK).await;
        let page = String::from_utf8_lossy(&body);
        assert!(page.contains(expected), "{route}");
        assert!(page.contains(&format!("src=\"{escaped}\"")), "{route}");
    }
}

#[tokio::test]
async fn avif_copies_keep_previews_zoom_and_cache_separate_from_originals() -> io::Result<()> {
    let source = RgbaImage::from_pixel(2500, 100, Rgba([0, 0, 255, 255]));
    let bytes = heifer::remux_metadata(
        &encode(&source, "avif")?,
        &heifer::MetadataPatch::new().with_xmp(heifer::MetadataAction::Replace(b"PRIVATE")),
    )
    .map_err(io::Error::other)?;
    compatibility_routes("AVIF", bytes).await
}

#[tokio::test]
async fn heic_public_protected_and_replaced_grid() -> io::Result<()> {
    compatibility_routes("HEIC", heic_tests::blue_grid()).await
}

#[tokio::test]
async fn jxl_public_protected_and_replaced_still() -> io::Result<()> {
    compatibility_routes("JXL", jxl_tests::private_blue()).await
}

#[tokio::test]
async fn jxl_gallery_rejects_misnamed_stills_across_refresh() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("GALLERIES", "featured");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let folder = cfg.photos_dir.join("featured");
    fs::create_dir_all(&folder)?;
    let raw = jxl_tests::blue(32, 16);
    let container = jxl_tests::private_blue();
    let png = solid(32, 16, [0, 0, 255, 255]);
    fs::write(folder.join("raw.JXL"), &raw)?;
    fs::write(folder.join("boxed.jxl"), &container)?;
    fs::write(folder.join("wrong.png"), &raw)?;
    fs::write(folder.join("swap.png"), &png)?;
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let page = get(&app, "/featured", StatusCode::OK).await;
    let page = String::from_utf8_lossy(&page);
    assert!(page.contains("swap.png"));
    for hidden in ["wrong.png", "raw.JXL", "boxed.jxl"] {
        assert!(!page.contains(hidden), "{hidden}");
    }
    get(&app, "/images/featured/wrong.png", StatusCode::NOT_FOUND).await;
    let library = Library::scan(&cfg, None, None)?;
    for path in ["featured/raw.JXL", "featured/boxed.jxl"] {
        job(&library, path, 400, "webp").run(&library)?;
    }
    fs::write(folder.join("swap.png"), &container)?;
    fs::write(folder.join("wrong.png"), &png)?;
    let original_url = "/images/featured/swap.png?original";
    get(&app, original_url, StatusCode::NOT_FOUND).await;
    state.refresh(&cfg, content, 2026)?;
    let page = get(&app, "/featured", StatusCode::OK).await;
    let page = String::from_utf8_lossy(&page);
    assert!(!page.contains("swap.png"));
    assert!(page.contains("wrong.png"));
    get(&app, original_url, StatusCode::NOT_FOUND).await;
    for name in ["raw.JXL", "boxed.jxl"] {
        assert!(page.contains(&format!("{name}?w=400&amp;format=webp&amp;hash=")));
    }
    Ok(())
}

#[tokio::test]
async fn jxl_about_waits_for_verified_webp() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = "about/portrait.jxl";
    let mut env = Env::empty();
    env.set("ABOUT_PHOTO", path);
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    fs::create_dir_all(cfg.photos_dir.join("about"))?;
    fs::write(cfg.photos_dir.join(path), jxl_tests::private_blue())?;
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let cold = get(&app, "/about", StatusCode::OK).await;
    assert!(!String::from_utf8_lossy(&cold).contains(path));
    let library = Library::scan(&cfg, None, None)?;
    job(&library, path, 400, "webp").run(&library)?;
    state.refresh(&cfg, content, 2026)?;
    let hot = get(&app, "/about", StatusCode::OK).await;
    assert!(String::from_utf8_lossy(&hot).contains("portrait.jxl?w=400&amp;format=webp&amp;hash="));
    let warm = Library::scan(&cfg, None, None)?;
    let file = &warm.photos[path].variants[0].file;
    fs::remove_file(cfg.cache_dir.join(file))?;
    get(
        &app,
        "/images/about/portrait.jxl?w=400&format=webp",
        StatusCode::NOT_FOUND,
    )
    .await;
    Ok(())
}

async fn check_cold_gallery(app: &Router, path: &str) {
    let home = get(app, "/", StatusCode::OK).await;
    assert!(!String::from_utf8_lossy(&home).contains(path));
    get(
        app,
        &format!("/images/{path}?w=400&format=webp"),
        StatusCode::NOT_FOUND,
    )
    .await;
}

async fn compatibility_routes(extension: &str, bytes: Vec<u8>) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = format!("featured/blue.{extension}");
    let path = path.as_str();
    let url = format!("/images/{path}");
    let url = url.as_str();
    let mut env = Env::empty();
    env.set("GALLERIES", "featured")
        .set("PUBLIC_URL", "https://photos.example");
    let (plain, content) = startup_at(&env, dir.path()).expect("config");
    fs::create_dir_all(plain.photos_dir.join("featured"))?;
    fs::write(plain.photos_dir.join(path), &bytes)?;
    let library = Library::scan(&plain, None, None)?;
    let cold = router_with(AppState::new(&plain, content.clone(), 2026)?);
    check_cold_gallery(&cold, path).await;
    job(&library, path, 400, "webp").run(&library)?;
    let state = AppState::new(&plain, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let page = get(&app, "/", StatusCode::OK).await;
    let page = String::from_utf8_lossy(&page);
    assert!(page.contains(&format!("{path}?w=400&amp;format=webp")));
    assert!(!page.contains(&format!("{path}?original")));
    assert!(!page.contains("data-zoom="));
    assert_eq!(
        get(&app, &format!("{url}?original"), StatusCode::OK).await,
        bytes
    );
    check_unmarked(
        &get(&app, &format!("{url}?w=400"), StatusCode::OK).await,
        (400, 16),
    );
    job(&library, path, DETAIL, "webp").run(&library)?;
    state.refresh(&plain, content, 2026)?;
    check_compatibility_zoom(&app, path, false).await;

    fs::create_dir_all(dir.path().join("config"))?;
    fs::write(
        dir.path().join("config/watermark.png"),
        solid(32, 12, [255, 0, 0, 255]),
    )?;
    env.set("WATERMARK_POSITION", "center")
        .set("WATERMARK_SIZE", "50")
        .set("WATERMARK_OPACITY", "100");
    for mode in ["true", "unmarked"] {
        env.set("PROTECT_ORIGINALS", mode);
        let (cfg, content) = startup_at(&env, dir.path()).expect("config");
        let state = AppState::new(&cfg, content.clone(), 2026)?;
        let app = router_with(state.clone());
        get(&app, url, StatusCode::NOT_FOUND).await;
        let library = Library::scan(&cfg, None, None)?;
        assert_eq!(library.photos[path].variants, []);
        let share = format!("/photo/featured.photo-{}", library.photos[path].id);
        let mut queue = Pipeline::new(1);
        queue.reconcile(Arc::new(library), false);
        for (w, format) in [(400, "webp"), (400, "avif"), (DETAIL, "webp")] {
            queue
                .pending
                .iter()
                .find(|j| j.w == w && j.format == format)
                .expect("scheduled")
                .run(&queue.library)?;
        }
        state.refresh(&cfg, content, 2026)?;
        check_compatibility_zoom(&app, path, mode == "true").await;
        let page = get(&app, &share, StatusCode::OK).await;
        let page = String::from_utf8_lossy(&page);
        assert!(
            page.contains("data-zoom=\"2500 100 ") && page.contains("og:image"),
            "{mode}"
        );
        let thumbnail = get(&app, url, StatusCode::OK).await;
        let zoom = get(&app, &format!("{url}?original"), StatusCode::OK).await;
        let avif = get(&app, &format!("{url}?w=400&format=avif"), StatusCode::OK).await;
        for copy in [&thumbnail, &zoom, &avif] {
            assert_ne!(copy.as_ref(), bytes);
            assert!(!copy.windows(7).any(|s| s == b"PRIVATE"));
        }
        let decoded = heifer::decode(&avif).map_err(io::Error::other)?;
        assert_eq!((decoded.width, decoded.height), (400, 16));
        if mode == "true" {
            check_mark(&thumbnail, 400);
            check_mark(&zoom, 2500);
        } else {
            check_unmarked(&thumbnail, (400, 16));
            check_unmarked(&zoom, (2500, 100));
        }
        let warm = Library::scan(&cfg, None, None)?;
        assert_eq!(warm.photos[path].variants.len(), 3);
        assert_eq!(fs::read(plain.photos_dir.join(path))?, bytes);
        if mode == "unmarked" {
            fs::write(cfg.photos_dir.join(path), &bytes[..bytes.len() - 1])?;
            get(&app, &format!("{url}?original"), StatusCode::NOT_FOUND).await;
            let broken = Library::scan(&cfg, None, None)?;
            assert_eq!(broken.photos[path].variants, []);
        }
    }
    Ok(())
}

async fn check_compatibility_zoom(app: &Router, path: &str, marked: bool) {
    let page = get(app, "/", StatusCode::OK).await;
    let page = String::from_utf8_lossy(&page);
    let viewer = page.split_once("class=\"viewer\"").expect("viewer").1;
    let url = viewer.split_once(" src=\"").expect("fallback").1;
    let url = url.split('"').next().expect("URL").replace("&amp;", "&");
    assert!(url.contains(&format!("{path}?w=3840&format=webp&hash=")));
    assert!(viewer.contains("data-zoom=\"2500 100 "));
    let copy = get(app, &url, StatusCode::OK).await;
    assert!(!copy.windows(7).any(|s| s == b"PRIVATE"));
    if marked {
        check_mark(&copy, 2500);
    } else {
        check_unmarked(&copy, (2500, 100));
    }
}

#[tokio::test]
async fn protected_gallery_previews_and_zoom_only_serve_marked_pixels() -> io::Result<()> {
    protected_routes("true").await
}

#[tokio::test]
async fn unmarked_gallery_previews_and_zoom_ignore_installed_artwork() -> io::Result<()> {
    protected_routes("unmarked").await
}

async fn protected_routes(mode: &str) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("GALLERIES", "featured,film")
        .set("HOME_PAGE", "covers")
        .set("PROTECT_ORIGINALS", mode)
        .set("WATERMARK_POSITION", "center")
        .set("WATERMARK_OPACITY", "100")
        .set("WATERMARK_SIZE", "50");
    fs::create_dir(dir.path().join("config"))?;
    fs::write(
        dir.path().join("config/watermark.png"),
        solid(32, 12, [255, 0, 0, 255]),
    )?;
    let (cfg, content) = startup_at(&env, dir.path()).expect("config");
    let source = solid(4200, 840, [0, 0, 255, 255]);
    fs::create_dir_all(cfg.photos_dir.join("featured"))?;
    fs::write(cfg.photos_dir.join(PATH), &source)?;
    let mut broken = include_bytes!("../../../tests/fixtures/wide.avif").to_vec();
    let media = broken
        .windows(4)
        .position(|tag| tag == b"mdat")
        .expect("media");
    broken[media + 4..].fill(0);
    fs::write(cfg.photos_dir.join("featured/skip.avif"), broken)?;
    fs::write(
        cfg.photos_dir.join("failed.png"),
        profiled_png(vec![0; 256]),
    )?;
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let library = Library::scan(&cfg, None, None)?;
    let id = &library.photos[PATH].id;
    let share = format!("/photo/featured.photo-{id}");
    let mut queue = Pipeline::new(1);
    queue.reconcile(Arc::new(library), false);
    let library = &queue.library;
    for path in ["featured/skip.avif", "failed.png"] {
        let task = queue
            .pending
            .iter()
            .find(|job| job.path == path && job.format == "webp")
            .expect("scheduled");
        assert!(task.run(library).is_err());
    }
    for url in [
        URL,
        &share,
        "/images/featured/skip.avif?original",
        "/images/failed.png",
        "/config/watermark.png",
    ] {
        get(&app, url, StatusCode::NOT_FOUND).await;
    }
    for task in &queue.pending {
        if task.path == PATH && task.format == "webp" && matches!(task.w, 400 | DETAIL) {
            task.run(library)?;
        }
    }
    state.refresh(&cfg, content, 2026)?;
    let page = String::from_utf8(get(&app, &share, StatusCode::OK).await.to_vec()).expect("HTML");
    assert!(page.contains("data-zoom=\"3840 768 "));
    assert!(!page.contains("skip.avif"));
    assert!(!page.contains("?w=3840"));
    let (_, rest) = page
        .split_once("property=\"og:image\" content=\"https://photos.example")
        .expect("preview");
    let preview = rest.split('"').next().expect("URL");
    assert!(preview.contains("&amp;mark="));
    assert_eq!(preview.contains("mark=unmarked-v1"), mode == "unmarked");
    let check_copy = |bytes: &[u8], width| {
        assert_ne!(bytes, source);
        if mode == "true" {
            check_mark(bytes, width);
        } else {
            check_unmarked(bytes, (width, width / 5));
        }
    };
    let xml = get(&app, "/sitemap.xml", StatusCode::OK).await;
    assert!(String::from_utf8_lossy(&xml).contains(preview));
    for url in [
        URL,
        &preview.replace("&amp;", "&"),
        "/%69mages/featured/sky.png?w=9999&hash=stale&format=gif",
    ] {
        check_copy(&get(&app, url, StatusCode::OK).await, 400);
    }
    let detail = get(&app, &format!("{URL}?original&format=png"), StatusCode::OK).await;
    check_copy(&detail, DETAIL);
    check_protected_cover(&app, preview, &detail).await;
    check_head(&app, detail.len()).await;
    assert_eq!(fs::read(cfg.photos_dir.join(PATH))?, source);
    fs::write(cfg.photos_dir.join(PATH), solid(60, 50, [0, 255, 0, 255]))?;
    get(&app, URL, StatusCode::NOT_FOUND).await;
    get(&app, &share, StatusCode::NOT_FOUND).await;
    Ok(())
}

async fn check_protected_cover(app: &Router, preview: &str, detail: &Bytes) {
    let home = get(app, "/", StatusCode::OK).await;
    let home = String::from_utf8_lossy(&home);
    assert!(home.contains(preview));
    assert!(!home.contains("skip.avif"));
    let (_, fallback) = home
        .split_once(r#"src="/images/featured/sky.png?"#)
        .expect("cover");
    let query = fallback
        .split('"')
        .next()
        .expect("query")
        .replace("&amp;", "&");
    assert_eq!(
        &get(app, &format!("{URL}?{query}"), StatusCode::OK).await,
        detail
    );
}

async fn check_head(app: &Router, size: usize) {
    let req = Request::builder()
        .uri(format!("{URL}?%6Friginal"))
        .method("HEAD")
        .body(Body::empty())
        .expect("HEAD");
    let head = app.clone().oneshot(req).await.expect("router");
    assert_eq!(head.headers()["content-length"], size.to_string());
    assert_eq!(head.headers()["content-type"], "image/webp");
    assert_eq!(head.headers()["cache-control"], "no-store");
}

#[tokio::test]
async fn unmarked_about_strips_metadata_and_never_falls_back_to_the_file() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = "about/profile.png";
    let url = "/images/about/profile.png?original";
    let mut env = Env::empty();
    env.set("PROTECT_ORIGINALS", "unmarked");
    fs::create_dir_all(root.path().join("photos/about"))?;
    let mut source = Vec::new();
    let mut encoder = png::Encoder::new(&mut source, 120, 80);
    encoder
        .add_text_chunk("Comment".into(), "PRIVATE".into())
        .expect("text");
    let mut writer = encoder.write_header().expect("header");
    writer.write_image_data(&[127; 120 * 80]).expect("pixels");
    writer.finish().expect("PNG");
    assert!(source.windows(7).any(|s| s == b"PRIVATE"));
    fs::write(root.path().join("photos").join(path), &source)?;
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let about = get(&app, "/about", StatusCode::OK).await;
    assert!(!String::from_utf8_lossy(&about).contains(path));
    get(&app, url, StatusCode::NOT_FOUND).await;
    let library = Library::scan(&cfg, None, None)?;
    for format in ["webp", "avif"] {
        job(&library, path, 400, format).run(&library)?;
    }
    state.refresh(&cfg, content, 2026)?;
    let about = get(&app, "/about", StatusCode::OK).await;
    assert!(String::from_utf8_lossy(&about).contains(path));
    for uri in [url, "/images/about/profile.png?w=400&format=avif"] {
        let copy = get(&app, uri, StatusCode::OK).await;
        assert_ne!(copy, source);
        assert!(!copy.windows(7).any(|s| s == b"PRIVATE"));
        if uri == url {
            let image = image::load_from_memory(&copy).expect("WebP");
            assert_eq!((image.width(), image.height()), (120, 80));
        } else {
            assert!(copy.windows(8).any(|s| s == b"ftypavif"));
        }
    }
    let warm = Library::scan(&cfg, None, None)?;
    for variant in &warm.photos[path].variants {
        fs::remove_file(cfg.cache_dir.join(&variant.file))?;
    }
    get(&app, url, StatusCode::NOT_FOUND).await;
    get(&app, "/images/about/profile.png", StatusCode::NOT_FOUND).await;
    Ok(())
}

#[tokio::test]
async fn protected_home_and_navigation_follow_the_first_ready_gallery() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("PROTECT_ORIGINALS", "true")
        .set("GALLERIES", "featured,film")
        .set("SHOW_PLACEHOLDERS", "false");
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/watermark.png"),
        solid(12, 12, [255, 0, 0, 255]),
    )?;
    fs::create_dir_all(root.path().join("photos/featured"))?;
    fs::create_dir_all(root.path().join("photos/film"))?;
    fs::write(
        root.path().join("photos/featured/a.avif"),
        include_bytes!("../../../tests/fixtures/wide.avif"),
    )?;
    fs::write(
        root.path().join("photos/film/b.jpg"),
        include_bytes!("../../../tests/fixtures/wide.jpeg"),
    )?;
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let empty = get(&app, "/", StatusCode::OK).await;
    assert!(String::from_utf8_lossy(&empty).contains("href=\"/featured\""));
    let library = Library::scan(&cfg, None, None)?;
    job(&library, "film/b.jpg", 400, "webp").run(&library)?;
    state.refresh(&cfg, content.clone(), 2026)?;
    let warm = router_with(AppState::new(&cfg, content, 2026)?);
    for site in [&app, &warm] {
        let home = get(site, "/", StatusCode::OK).await;
        assert_eq!(home, get(site, "/film", StatusCode::OK).await);
        let html = String::from_utf8_lossy(&home);
        assert!(html.contains("images/film/b.jpg"));
        assert!(html.contains("href=\"/film\" aria-current=\"page\""));
        assert!(!html.contains("href=\"/featured\""));
        get(site, "/featured", StatusCode::NOT_FOUND).await;
        get(
            site,
            "/images/featured/a.avif?original",
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    Ok(())
}

#[tokio::test]
async fn protected_auto_gallery_waits_for_a_marked_copy_and_keeps_its_folder() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("GALLERIES", "auto")
        .set("PUBLIC_URL", "https://photos.example")
        .set("PROTECT_ORIGINALS", "true")
        .set("WATERMARK_POSITION", "center")
        .set("WATERMARK_OPACITY", "100");
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/watermark.png"),
        solid(12, 12, [255, 0, 0, 255]),
    )?;
    let path = "Iceland 2026/ice.png";
    fs::create_dir_all(root.path().join("photos/Iceland 2026"))?;
    fs::write(
        root.path().join("photos").join(path),
        solid(320, 240, [0, 0, 255, 255]),
    )?;
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let library = Library::scan(&cfg, None, None)?;
    let key = format!("Iceland-2026.photo-{}", library.photos[path].id);
    let share = format!("/photo/{key}");
    let original = "/images/Iceland%202026/ice.png?original";
    for url in ["/Iceland-2026", original, &share] {
        get(&app, url, StatusCode::NOT_FOUND).await;
    }
    job(&library, path, 400, "webp").run(&library)?;
    state.refresh(&cfg, content, 2026)?;
    let html = get(&app, &share, StatusCode::OK).await;
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains(&format!("data-key=\"{key}\"")));
    assert!(html.contains("images/Iceland%202026/ice.png?photo="));
    let map = get(&app, "/sitemap.xml", StatusCode::OK).await;
    assert!(String::from_utf8_lossy(&map).contains("ice.png?photo="));
    check_mark(&get(&app, original, StatusCode::OK).await, 320);
    Ok(())
}

#[tokio::test]
async fn protected_small_webp_needs_its_own_copy() -> io::Result<()> {
    small_webp("true").await?;
    small_webp("unmarked").await
}

async fn small_webp(mode: &str) -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    env.set("PROTECT_ORIGINALS", mode)
        .set("WATERMARK_POSITION", "center")
        .set("WATERMARK_OPACITY", "100");
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/watermark.png"),
        solid(8, 8, [255, 0, 0, 255]),
    )?;
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    fs::create_dir_all(cfg.photos_dir.join("featured"))?;
    let path = "featured/small.webp";
    let bytes = encode(
        &RgbaImage::from_pixel(200, 120, Rgba([0, 0, 255, 255])),
        "webp",
    )?;
    fs::write(cfg.photos_dir.join(path), &bytes)?;
    let library = Arc::new(Library::scan(&cfg, None, None)?);
    let mut queue = Pipeline::new(1);
    queue.reconcile(library.clone(), false);
    assert_eq!(queue.pending.len(), 2);
    // A copied original with a matching hash and natural dimensions is
    // still an invalid cache hit, even on a cold start.
    manifest::publish(&library, path, 400, "webp", &bytes)?;
    assert_eq!(
        Library::scan(&cfg, None, None)?.photos[path].variants.len(),
        0
    );
    queue.pending[0].run(&library)?;
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let copy = get(&app, "/images/featured/small.webp?original", StatusCode::OK).await;
    assert_ne!(copy, bytes);
    if mode == "true" {
        check_mark(&copy, 200);
    } else {
        check_unmarked(&copy, (200, 120));
    }
    Ok(())
}

#[tokio::test]
async fn switching_modes_rejects_old_copies_and_late_writes() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir_all(root.path().join("photos/featured"))?;
    fs::write(
        root.path().join("photos").join(PATH),
        solid(800, 400, [0, 0, 255, 255]),
    )?;
    let mut env = Env::empty();
    let mut previous = None;
    for mode in ["false", "unmarked", "true", "unmarked", "false"] {
        env.set("PROTECT_ORIGINALS", mode);
        if mode == "true" {
            fs::create_dir(root.path().join("config"))?;
            fs::write(
                root.path().join("config/watermark.png"),
                solid(12, 12, [255, 0, 0, 255]),
            )?;
        }
        let (cfg, content) = startup_at(&env, root.path()).expect("config");
        let next = Library::scan(&cfg, previous.as_ref(), None)?;
        assert_eq!(next.photos[PATH].variants.len(), 0);
        if let Some(old) = previous {
            job(&old, PATH, 400, "webp").run(&old)?;
            let stale = &old.photos[PATH].variants[0];
            assert_eq!(
                Library::scan(&cfg, None, None)?.photos[PATH].variants.len(),
                0
            );
            let app = router_with(AppState::new(&cfg, content, 2026)?);
            let uri = format!("{URL}?original&w=400&hash={}", stale.hash);
            if mode == "false" {
                assert_eq!(
                    get(&app, &uri, StatusCode::OK).await,
                    fs::read(cfg.photos_dir.join(PATH))?
                );
            } else {
                get(&app, &uri, StatusCode::NOT_FOUND).await;
            }
        }
        job(&next, PATH, 400, "webp").run(&next)?;
        previous = Some(Library::scan(&cfg, None, None)?);
    }
    Ok(())
}

#[tokio::test]
async fn settings_and_mark_replacements_invalidate_old_cache_and_late_jobs() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = Env::empty();
    let (cfg, _) = startup_at(&env, root.path()).expect("config");
    fs::create_dir_all(cfg.photos_dir.join("featured"))?;
    let source = solid(800, 400, [0, 0, 255, 255]);
    fs::write(cfg.photos_dir.join(PATH), &source)?;
    let plain = Library::scan(&cfg, None, None)?;
    job(&plain, PATH, 400, "webp").run(&plain)?;
    let warm = Library::scan(&cfg, None, None)?;
    let stale = warm.photos[PATH].variants[0].clone();
    fs::create_dir(&cfg.config_dir)?;
    let mark = cfg.config_dir.join("watermark.png");
    fs::write(&mark, solid(12, 12, [255, 0, 0, 255]))?;
    let (cfg, content) = startup_at(&env, root.path()).expect("mark");
    let marked = Library::scan(&cfg, Some(&warm), None)?;
    assert_eq!(marked.photos[PATH].variants.len(), 0);
    job(&plain, PATH, 400, "webp").run(&plain)?;
    job(&marked, PATH, 400, "webp").run(&marked)?;
    job(&marked, PATH, 400, "avif").run(&marked)?;
    let warm = Library::scan(&cfg, None, None)?;
    assert_eq!(warm.photos[PATH].variants.len(), 2);
    assert_ne!(warm.photos[PATH].variants[0].hash, stale.hash);
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    assert_eq!(
        get(&app, &format!("{URL}?original"), StatusCode::OK).await,
        source
    );
    env.set("PROTECT_ORIGINALS", "true");
    let (cfg, content) = startup_at(&env, root.path()).expect("protected");
    let app = router_with(AppState::new(&cfg, content.clone(), 2026)?);
    get(
        &app,
        &format!("{URL}?w=400&hash={}", stale.hash),
        StatusCode::NOT_FOUND,
    )
    .await;
    let protected = Library::scan(&cfg, None, None)?;
    job(&protected, PATH, 400, "webp").run(&protected)?;
    let warm = Library::scan(&cfg, None, None)?;
    let file = cfg.cache_dir.join(&warm.photos[PATH].variants[0].file);
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    fs::write(file, &source)?;
    get(&app, &format!("{URL}?original"), StatusCode::NOT_FOUND).await;
    assert_eq!(
        Library::scan(&cfg, None, None)?.photos[PATH].variants.len(),
        0
    );
    job(&protected, PATH, 400, "webp").run(&protected)?;
    for (key, value) in [
        ("WATERMARK_SIZE", "30"),
        ("WATERMARK_OPACITY", "80"),
        ("WATERMARK_POSITION", "top-right"),
    ] {
        env.set(key, value);
        let (cfg, _) = startup_at(&env, root.path()).expect("new settings");
        let next = Library::scan(&cfg, None, None)?;
        assert_eq!(next.photos[PATH].variants.len(), 0);
        job(&next, PATH, 400, "webp").run(&next)?;
    }
    fs::write(mark, solid(12, 12, [0, 255, 0, 255]))?;
    let (cfg, _) = startup_at(&env, root.path()).expect("new mark");
    assert_eq!(
        Library::scan(&cfg, None, None)?.photos[PATH].variants.len(),
        0
    );
    Ok(())
}
