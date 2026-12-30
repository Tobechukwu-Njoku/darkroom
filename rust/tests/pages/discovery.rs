//! Synthetic 32×16 solid-colour rasters and an 1800×3600 PNG. The two
//! prebuilt WebP files are sharp's fit-inside results at w=400 and w=2000.
use super::{get, request};
use darkroom::{AppState, config::Config, jsenv::Env, router_with, startup_at};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::symlink, path::Path};

const JPEG: &[u8] = include_bytes!("../fixtures/wide.jpeg");
// Both reuse wide.avif's 32×16 coded pixels. The first associates a 16×16
// top-left clean aperture. The second associates irot=1 but not a later irot=0.
const CROP: &[u8] = include_bytes!("../fixtures/crop.avif");
const TURN: &[u8] = include_bytes!("../fixtures/turn.avif");
const TALL: &[u8] = include_bytes!("../fixtures/tall.png");
const SMALL: &[u8] = include_bytes!("../fixtures/400.webp");
const LARGE: &[u8] = include_bytes!("../fixtures/2000.webp");

#[tokio::test]
#[ignore = "requires Node, Playwright and its browsers"]
async fn gallery_update_browsers() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let folder = root.path().join("photos/film");
    fs::create_dir_all(&folder)?;
    fs::create_dir(root.path().join("photos/urban"))?;
    fs::create_dir(root.path().join("config"))?;
    fs::create_dir(root.path().join("cache"))?;
    fs::write(
        root.path().join("config/downloads.json"),
        r#"[{"gallery":"film","default":"original"}]"#,
    )?;
    fs::write(
        root.path().join("config/content.json"),
        include_bytes!("../fixtures/translations.json"),
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film,urban")
        .set("SHOW_PLACEHOLDERS", "false")
        .set("MULTILINGUAL", "true")
        .set("DOWNLOADS", "true")
        .set("PROTECT_ORIGINALS", "unmarked")
        .set("ENCODE_CONCURRENCY", "1")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, model, 2026)?;
    let watch = tokio::spawn(state.clone().watch(cfg)?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, router_with(state)).await });
    let status = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .args(["tests/gallery-updates.cjs", &url])
            .arg(folder)
            .status()
    })
    .await?;
    server.abort();
    watch.abort();
    assert!(status?.success());
    Ok(())
}

fn oriented(n: u8) -> Vec<u8> {
    // APP1 marker, Exif identifier and a single little-endian TIFF SHORT (Orientation).
    let mut bytes = vec![255, 216, 255, 225, 0, 34];
    bytes.extend_from_slice(b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0");
    bytes.extend([n, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(&JPEG[2..]);
    bytes
}

fn with_thumbnail() -> Vec<u8> {
    let mut bytes = oriented(6);
    // Point IFD0 at an IFD1 containing JPEGInterchangeFormat and length.
    bytes.truncate(34);
    bytes.extend(26_u32.to_le_bytes());
    bytes.extend(2_u16.to_le_bytes());
    for (tag, value) in [
        (0x201_u16, 56_u32),
        (0x202, u32::try_from(JPEG.len()).expect("tiny JPEG")),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend([4, 0, 1, 0, 0, 0]);
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes.extend(JPEG);
    let len = u16::try_from(bytes.len() - 4).expect("small APP1");
    bytes[4..6].copy_from_slice(&len.to_be_bytes());
    bytes.extend(&JPEG[2..]);
    bytes
}

fn site(root: &Path) -> (Config, AppState) {
    let (cfg, model) = startup_at(&Env::empty(), root).expect("startup");
    let state = AppState::new(&cfg, model, 2026).expect("generation");
    (cfg, state)
}

fn refresh(root: &Path, state: &AppState) {
    let (cfg, model) = startup_at(&Env::empty(), root).expect("reload");
    state.refresh(&cfg, model, 2026).expect("refresh");
}

fn index(cfg: &Config) -> Value {
    serde_json::from_slice(&fs::read(cfg.cache_dir.join("manifest.json")).expect("manifest"))
        .expect("valid")
}

fn hash(data: &[u8]) -> String {
    format!(
        "{:x}",
        axum::body::Bytes::copy_from_slice(&Sha256::digest(data))
    )
}

fn photo_link(html: &str, n: usize) -> &str {
    html.split("class=\"permalink\" href=\"")
        .nth(n)
        .expect("photo link")
        .split_once('"')
        .expect("href")
        .0
}

fn first_photo_id(html: &str) -> &str {
    photo_link(html, 1).split_once("#photo-").expect("id").1
}

fn webp_url(url: &str, width: u32, bytes: &[u8], id: &str) -> String {
    format!(
        "{url}?w={width}&format=webp&hash={}&photo={id}",
        hash(bytes)
    )
}

fn viewer_src(html: &str) -> String {
    html.split_once("class=\"viewer\"")
        .expect("viewer")
        .1
        .split_once(" src=\"")
        .expect("image")
        .1
        .split_once('"')
        .expect("URL")
        .0
        .replace("&amp;", "&")
}

#[tokio::test]
async fn renumbering_keeps_links_but_replacing_the_original_retires_them() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let heron = dir.join("01-heron.jpg");
    let coast = dir.join("02-coast.avif");
    fs::write(&heron, oriented(1))?;
    fs::write(&coast, CROP)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let watch = tokio::spawn(state.clone().watch(cfg.clone())?);
    wait_for(&app, "/featured", "02-coast.avif?w=400").await;
    watch.abort();
    let _ = watch.await;
    let first = get(&app, "/featured").await;
    let renamed = dir.join("03-heron.jpg");
    fs::rename(heron, &renamed)?;
    refresh(root.path(), &state);
    let next = get(&app, "/featured").await;
    assert_eq!(photo_link(first.text(), 1), photo_link(next.text(), 2));
    assert_eq!(photo_link(first.text(), 2), photo_link(next.text(), 1));
    let src = viewer_src(next.text());
    assert_eq!(get(&app, &src).await.headers["content-type"], "image/webp");

    let replacement = root.path().join("new.avif");
    fs::write(&replacement, TURN)?;
    fs::rename(replacement, coast)?;
    for reload in [false, true] {
        if reload {
            refresh(root.path(), &state);
        }
        assert_eq!(get(&app, &src).await.code, 404);
        assert_eq!(get(&app, "/images/featured/02-coast.avif").await.body, TURN);
    }
    let waiting = get(&app, "/featured").await;
    assert!(!waiting.text().contains("02-coast.avif"));
    let watch = tokio::spawn(state.clone().watch(cfg)?);
    wait_for(&app, "/featured", "02-coast.avif?w=400").await;
    watch.abort();
    let _ = watch.await;
    let replaced = get(&app, "/featured").await;
    assert!(!replaced.text().contains(first_photo_id(next.text())));
    assert_eq!(get(&app, &src).await.code, 404);
    let copy = get(&app, &viewer_src(replaced.text())).await;
    assert_eq!(copy.headers["content-type"], "image/webp");
    assert_eq!(imagesize::blob_size(&copy.body).expect("image").height, 32);

    // A same-size edit can keep both the inode and the original mtime.
    let modified = fs::metadata(&renamed)?.modified()?;
    fs::write(&renamed, oriented(6))?;
    fs::File::open(&renamed)?.set_modified(modified)?;
    refresh(root.path(), &state);
    let edited = get(&app, "/featured").await;
    assert!(!edited.text().contains(first_photo_id(first.text())));
    Ok(())
}

#[tokio::test]
async fn links_follow_the_original_across_scanned_and_curated_orders() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let path = dir.join("2 #pier.jpg");
    fs::write(&path, JPEG)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let first = get(&app, "/index.html").await;
    let link = photo_link(first.text(), 1);
    let id = link.strip_prefix("/featured#photo-").expect("gallery URL");
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));

    fs::write(dir.join("1.jpg"), JPEG)?;
    refresh(root.path(), &state);
    let reordered = get(&app, "/featured").await;
    assert_ne!(photo_link(reordered.text(), 1), link);
    assert_eq!(photo_link(reordered.text(), 2), link);

    fs::create_dir_all(&cfg.config_dir)?;
    fs::write(
        cfg.content_json(),
        r#"{"categories":[{
        "id":"featured","layout":"film","title":"Coast","photos":[
            {"src":"./images/featured/2%20%23pier.jpg?original","w":1,"h":1,"photoId":"fake"},
            {"src":"images/featured/1.jpg","w":1,"h":1}
        ]
    }]}"#,
    )?;
    refresh(root.path(), &state);
    let curated = get(&app, "/featured").await;
    assert_eq!(photo_link(curated.text(), 1), link);
    assert!(!curated.text().contains("fake"));

    fs::remove_file(&path)?;
    refresh(root.path(), &state);
    let missing = get(&app, "/featured").await;
    assert!(!missing.text().contains(id));
    assert_eq!(
        photo_link(missing.text(), 1),
        photo_link(reordered.text(), 1)
    );
    fs::write(path, oriented(6))?;
    refresh(root.path(), &state);
    let replacement = get(&app, "/featured").await;
    assert!(!replacement.text().contains(id));
    assert_ne!(photo_link(replacement.text(), 1), link);
    Ok(())
}

#[tokio::test]
async fn listing_dimensions_and_orientations() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(dir.join("empty"))?;
    for n in 1..=8 {
        fs::write(dir.join(format!("{n}.jpg")), oriented(n))?;
    }
    for (name, data) in [
        (
            "9.png",
            include_bytes!("../fixtures/rotated.png").as_slice(),
        ),
        (
            "a.webp",
            include_bytes!("../fixtures/rotated.webp").as_slice(),
        ),
        ("b.gif", include_bytes!("../fixtures/wide.gif").as_slice()),
        ("c.avif", include_bytes!("../fixtures/wide.avif").as_slice()),
        ("d.jpeg", b"broken"),
        ("notes.txt", b"notes"),
        (".hidden.jpg", JPEG),
    ] {
        fs::write(dir.join(name), data)?;
    }
    let (cfg, state) = site(root.path());
    let app = router_with(state);
    let response = get(&app, "/images/featured/").await;
    assert_eq!(response.headers["cache-control"], "no-store");
    assert_eq!(response.headers["content-type"], "application/json");
    let listing: Vec<Value> = serde_json::from_slice(&response.body)?;
    let manifest = index(&cfg);
    assert_eq!(listing.len(), 15);
    for (i, entry) in listing.iter().take(12).enumerate() {
        let name = entry["name"].as_str().expect("name");
        let photo = &manifest[format!("featured/{name}")];
        let orientation = [1, 2, 3, 4, 5, 6, 7, 8, 6, 6, 1, 1][i];
        let (w, h) = if orientation < 5 { (32, 16) } else { (16, 32) };
        assert_eq!(photo["orientation"], orientation, "{name}");
        assert_eq!(photo["width"], w, "{name}");
        assert_eq!(photo["height"], h, "{name}");
        assert_eq!(entry["isLandscape"], w > h, "{name}");
    }
    assert_eq!(
        listing[12],
        json!({"name":"d.jpeg","type":"file","isLandscape":false})
    );
    assert_eq!(
        listing[13],
        json!({"name":"empty","type":"directory","isLandscape":false})
    );
    assert_eq!(listing[14]["name"], "notes.txt");
    assert_eq!(get(&app, "/images/featured/empty/").await.text(), "[]");
    assert_eq!(
        get(&app, "/images/featured/d.jpeg?w=10").await.text(),
        "broken"
    );
    assert_eq!(get(&app, "/images/featured/notes.txt").await.code, 404);
    let page = get(&app, "/").await;
    assert_eq!(page.text().matches("<figure").count(), 11);
    assert!(!page.text().contains("c.avif"));
    assert_eq!(page.text().matches("width=\"16\" height=\"32\"").count(), 6);
    Ok(())
}

#[tokio::test]
async fn jpeg_fill_bytes_preserve_dimensions_and_exif_through_rendering() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let mut wide = JPEG.to_vec();
    wide.insert(2, 0xff);
    let mut rotated = oriented(6);
    rotated.splice(2..2, [0xff, 0xff]);
    let sof = rotated
        .windows(2)
        .position(|p| p == [0xff, 0xc0])
        .expect("baseline JPEG");
    rotated.insert(sof, 0xff);
    fs::write(dir.join("wide.jpeg"), &wide)?;
    fs::write(dir.join("turned.jpeg"), &rotated)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state);
    let listing: Value = serde_json::from_slice(&get(&app, "/images/featured/").await.body)?;
    assert_eq!(
        listing,
        json!([
            {"name":"turned.jpeg","type":"file","isLandscape":false},
            {"name":"wide.jpeg","type":"file","isLandscape":true}
        ])
    );
    assert_eq!(index(&cfg)["featured/turned.jpeg"]["orientation"], 6);
    let page = get(&app, "/").await;
    assert!(page.text().contains(r#"alt="Wide" width="32" height="16""#));
    assert!(
        page.text()
            .contains(r#"alt="Turned" width="16" height="32""#)
    );
    assert_eq!(
        get(&app, "/images/featured/turned.jpeg").await.body,
        rotated
    );
    Ok(())
}

#[tokio::test]
async fn urls_and_paths_stay_under_the_root_even_after_swaps() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/about");
    let outside = root.path().join("other");
    fs::create_dir_all(&dir)?;
    fs::create_dir(&outside)?;
    fs::write(outside.join("a.jpg"), b"private")?;
    fs::write(dir.join("a.jpg"), JPEG)?;
    fs::write(dir.join("é + #?.jpg"), JPEG)?;
    fs::write(dir.join("broken%ZZ.jpg"), JPEG)?;
    symlink(outside.join("a.jpg"), dir.join("link.jpg"))?;
    symlink(&outside, dir.join("linked"))?;
    let (_, state) = site(root.path());
    let app = router_with(state);
    assert_eq!(
        get(&app, "/images/about/%c3%a9%20%2B%20%23%3F.jpg")
            .await
            .body,
        JPEG
    );
    for path in [
        "../other/a.jpg",
        "%2e%2E/other/a.jpg",
        "%2Fother/a.jpg",
        "/other/a.jpg",
        "about%2fa.jpg",
        "about/%5ca.jpg",
        "about/a.jpg%00",
        "about/link.jpg",
        "about/linked/",
        "about/linked/a.jpg",
        "about/../about/a.jpg",
        "about/%FF.jpg",
        "about/broken%ZZ.jpg",
        "about/.hidden.jpg",
    ] {
        assert_eq!(
            get(&app, &format!("/images/{path}")).await.code,
            404,
            "{path}"
        );
    }
    assert!(!get(&app, "/images/about/").await.text().contains("link"));
    let path = "/images/about/a.jpg";
    let first = get(&app, path).await;
    assert_eq!(first.body, JPEG);
    assert_eq!(request(&app, "POST", path, &[]).await.code, 405);
    fs::remove_file(dir.join("a.jpg"))?;
    symlink(outside.join("a.jpg"), dir.join("a.jpg"))?;
    assert_eq!(
        request(&app, "GET", path, &[("if-none-match", first.tag())])
            .await
            .code,
        404
    );
    fs::rename(&dir, root.path().join("moved"))?;
    symlink(&outside, dir)?;
    assert_eq!(get(&app, path).await.code, 404);
    Ok(())
}

#[tokio::test]
async fn drop_replace_remove_refreshes_every_encoding_and_portrait() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    let about = root.path().join("photos/about");
    fs::create_dir_all(&dir)?;
    fs::create_dir(&about)?;
    let (_, state) = site(root.path());
    let app = router_with(state.clone());
    let file = dir.join("2-pier--FULL.jpg");
    let path = "/images/featured/2-pier--FULL.jpg";
    let mut previous = get(&app, "/").await;
    for n in [1, 2, 6, 0] {
        let mut tags = vec![];
        for encoding in ["identity", "br", "gzip"] {
            tags.push((
                encoding,
                request(&app, "GET", "/", &[("accept-encoding", encoding)])
                    .await
                    .tag()
                    .to_owned(),
            ));
        }
        let old = get(&app, path).await;
        let portrait = get(&app, "/about").await;
        if n == 0 {
            fs::remove_file(&file)?;
            fs::remove_file(about.join("1 me.jpg"))?;
        } else {
            fs::write(&file, oriented(n))?;
            fs::write(about.join("1 me.jpg"), oriented(n))?;
        }
        // Direct links are usable even before the watcher publishes the listing.
        let early = request(&app, "GET", path, &[("if-none-match", old.tag())]).await;
        assert_eq!(early.code, if n == 0 { 404 } else { 200 });
        refresh(root.path(), &state);
        let page = get(&app, "/").await;
        assert_ne!(previous.tag(), page.tag());
        assert_ne!(portrait.tag(), get(&app, "/about").await.tag());
        for (encoding, tag) in tags {
            let next = request(
                &app,
                "GET",
                "/",
                &[("accept-encoding", encoding), ("if-none-match", &tag)],
            )
            .await;
            assert_eq!(next.code, 200);
            assert_eq!(next.decoded(), page.body);
        }
        let response = request(&app, "GET", path, &[("if-none-match", old.tag())]).await;
        assert_eq!(response.tag(), early.tag());
        if n == 0 {
            assert_eq!(response.code, 404);
            assert!(!page.text().contains(path));
            assert_eq!(get(&app, "/images/featured/").await.text(), "[]");
        } else {
            assert_eq!(response.code, 200);
            assert_eq!(response.body, oriented(n));
            let listing: serde_json::Value =
                serde_json::from_slice(&get(&app, "/images/featured/").await.body)?;
            assert_eq!(listing[0]["isLandscape"], n != 6);
            assert_eq!(page.text().matches(path).count(), 4);
            assert!(page.text().contains("alt=\"Pier\""));
            assert!(
                get(&app, "/about")
                    .await
                    .text()
                    .contains("/images/about/1%20me.jpg?v=")
            );
        }
        previous = page;
    }
    Ok(())
}

#[tokio::test]
async fn primary_avif_geometry_drives_listing_and_markup() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("crop.avif"), CROP)?;
    let mut turned = TURN.to_vec();
    turned[8..28].copy_from_slice(b"mif1\0\0\0\0mif1miafavif");
    fs::write(dir.join("turn.avif"), turned)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let listing: Value = serde_json::from_slice(&get(&app, "/images/featured/").await.body)?;
    assert_eq!(
        listing,
        json!([
            {"name":"crop.avif","type":"file","isLandscape":false},
            {"name":"turn.avif","type":"file","isLandscape":false}
        ])
    );
    assert!(!get(&app, "/").await.text().contains(".avif?"));
    let watch = tokio::spawn(state.watch(cfg.clone())?);
    for name in ["crop", "turn"] {
        wait_for(&app, "/", &format!("{name}.avif?w=400&amp;format=webp")).await;
    }
    let manifest = index(&cfg);
    let page = get(&app, "/").await;
    for (name, alt, height, orientation) in [("crop", "Crop", 16, 1), ("turn", "Turn", 32, 8)] {
        let photo = &manifest[format!("featured/{name}.avif")];
        assert_eq!(photo["width"], 16);
        assert_eq!(photo["height"], height);
        assert_eq!(photo["orientation"], orientation);
        assert!(
            page.text()
                .contains(&format!(r#"alt="{alt}" width="16" height="{height}""#))
        );
    }
    watch.abort();
    let _ = watch.await;
    Ok(())
}

fn two_media_boxes() -> Vec<u8> {
    let avif = include_bytes!("../fixtures/wide.avif");
    let start = avif.windows(4).position(|b| b == b"mdat").expect("media") - 4;
    [avif.as_slice(), &avif[start..]].concat()
}

#[tokio::test]
async fn matching_display_size_does_not_authorize_unsupported_avif_derivatives()
-> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let transform = TURN
        .windows(4)
        .position(|tag| tag == b"irot")
        .expect("primary transform");
    let mut mirror = TURN.to_vec();
    mirror[transform..transform + 4].copy_from_slice(b"imir");
    let mut rotated = TURN.to_vec();
    rotated[transform + 4] = 2; // 180 degrees preserves both dimensions
    let multiple = two_media_boxes();
    let cases = [
        ("multiple", JPEG, multiple.as_slice(), 1),
        (
            "crop",
            include_bytes!("../fixtures/square.jpeg").as_slice(),
            CROP,
            1,
        ),
        ("mirror", JPEG, mirror.as_slice(), 2),
        ("rotated", JPEG, rotated.as_slice(), 3),
        (
            "plain",
            JPEG,
            include_bytes!("../fixtures/wide.avif").as_slice(),
            1,
        ),
    ];
    for (name, original, candidate, _) in cases {
        fs::write(dir.join(format!("{name}.jpeg")), original)?;
        fs::write(dir.join(format!("{name}.avif")), candidate)?;
    }
    let (cfg, state) = site(root.path());
    let mut manifest = index(&cfg);
    for (name, _, candidate, orientation) in cases {
        let path = format!("featured/{name}.jpeg");
        let display = &manifest[format!("featured/{name}.avif")];
        assert_eq!(display["orientation"], orientation);
        assert_eq!(display["width"], manifest[&path]["width"]);
        assert_eq!(display["height"], manifest[&path]["height"]);
        let source = &manifest[&path]["source"];
        let key = hash(&serde_json::to_vec(&("v3", &path, source))?);
        let file = format!("v3-{key}-400.avif");
        fs::write(cfg.cache_dir.join(&file), candidate)?;
        manifest[&path]["variants"] = json!([{
            "w":400,"format":"avif","file":file,"bytes":candidate.len(),"hash":hash(candidate)
        }]);
    }
    fs::write(
        cfg.cache_dir.join("manifest.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    refresh(root.path(), &state);
    let app = router_with(state);
    let checked = index(&cfg);
    for (name, original, candidate, _) in cases {
        // Transforms still apply to the displayed original, whose bytes are untouched.
        let direct = get(&app, &format!("/images/featured/{name}.avif")).await;
        assert_eq!(direct.headers["content-type"], "image/avif");
        assert_eq!(direct.body.as_ref(), candidate);
        let url = format!("/images/featured/{name}.jpeg?w=400");
        let response = get(&app, &url).await;
        let variants = &checked[format!("featured/{name}.jpeg")]["variants"];
        if name == "plain" {
            assert_eq!(response.headers["content-type"], "image/avif");
            assert_eq!(response.body.as_ref(), candidate);
            assert_eq!(variants[0]["hash"], hash(candidate));
        } else {
            assert_eq!(response.headers["content-type"], "image/jpeg", "{name}");
            assert_eq!(response.body.as_ref(), original);
            assert_eq!(*variants, json!([]));
            let tag = format!(r#""{}""#, hash(candidate));
            let conditional = request(&app, "GET", &url, &[("If-None-Match", &tag)]).await;
            assert_eq!(conditional.code, 200);
            assert_eq!(conditional.body.as_ref(), original);
        }
    }
    Ok(())
}

#[tokio::test]
async fn incompatible_or_truncated_variants_fall_back_even_with_matching_hashes()
-> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = "featured/wide.jpeg";
    fs::create_dir_all(root.path().join("photos/featured"))?;
    fs::write(root.path().join("photos").join(path), JPEG)?;
    let (cfg, state) = site(root.path());
    let mut manifest = index(&cfg);
    let photo = &mut manifest[path];
    let key = hash(&serde_json::to_vec(&("v3", path, &photo["source"]))?);
    let data = include_bytes!("../fixtures/rotated.webp");
    let avif = include_bytes!("../fixtures/wide.avif");
    let before_media = avif
        .windows(4)
        .position(|p| p == b"mdat")
        .expect("media box")
        - 4;
    let mut outside = avif.to_vec();
    let iloc = avif
        .windows(4)
        .position(|p| p == b"iloc")
        .expect("item location");
    // The fixture has a four-byte base offset. Move the primary item one
    // byte past the end while keeping a complete mdat and valid dimensions.
    assert_eq!(usize::from(outside[iloc + 19]), before_media + 8);
    outside[iloc + 19] += 1;
    for (w, format, bytes) in [
        (400, "avif", CROP),
        (800, "avif", TURN),
        (1600, "webp", data.as_slice()),
        (1600, "avif", &avif[..before_media]),
        (2000, "avif", &avif[..avif.len() - 1]),
        (2400, "avif", &outside[..]),
    ] {
        let raw = imagesize::blob_size(bytes).expect("raw dimensions");
        assert_eq!((raw.width, raw.height), (32, 16));
        let file = format!("v3-{key}-{w}.{format}");
        fs::write(cfg.cache_dir.join(&file), bytes)?;
        photo["variants"].as_array_mut().expect("ladder").push(
            json!({"file":file,"hash":hash(bytes),"bytes":bytes.len(),"w":w,"format":format}),
        );
    }
    fs::write(
        cfg.cache_dir.join("manifest.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    refresh(root.path(), &state);
    let app = router_with(state);
    for width in [400, 800, 1600] {
        let response = get(&app, &format!("/images/featured/wide.jpeg?w={width}")).await;
        assert_eq!(response.headers["content-type"], "image/jpeg");
        assert_eq!(response.body, JPEG);
    }
    assert_eq!(index(&cfg)[path]["variants"], json!([]));
    Ok(())
}

fn cache_tall_webps(cfg: &Config, path: &str) -> std::io::Result<String> {
    let mut manifest = index(cfg);
    let photo = &mut manifest[path];
    let key = hash(&serde_json::to_vec(&("v3", path, &photo["source"]))?);
    let mut variants = vec![];
    for (w, data) in [(400, SMALL), (2000, LARGE)] {
        let file = format!("v3-{key}-{w}.webp");
        fs::write(cfg.cache_dir.join(&file), data)?;
        variants
            .push(json!({"file":file,"hash":hash(data),"bytes":data.len(),"w":w,"format":"webp"}));
    }
    photo["variants"] = json!(variants);
    fs::write(
        cfg.cache_dir.join("manifest.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    Ok(key)
}

#[tokio::test]
async fn partial_ladder_survives_restart_and_never_requires_encoding() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = "featured/tall.png";
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("tall.png"), TALL)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let original = get(&app, "/").await;
    let key = cache_tall_webps(&cfg, path)?;
    refresh(root.path(), &state);
    assert_ne!(original.tag(), get(&app, "/").await.tag());
    let (_, warm) = site(root.path());
    let app = router_with(warm.clone());
    let page = get(&app, "/").await;
    let id = first_photo_id(page.text());
    assert_eq!(id, first_photo_id(original.text()));
    assert_eq!(get(&app, &viewer_src(page.text())).await.body, TALL);
    for (query, bytes) in [
        ("w=50", SMALL),
        ("w=400", SMALL),
        ("w=401", LARGE),
        ("w=0", LARGE),
        ("w=2000", LARGE),
        ("w=abc", LARGE),
        ("", LARGE),
        ("w=2001", TALL),
        ("w=9999", TALL),
    ] {
        let url = format!("/images/{path}?{query}");
        let res = get(&app, &url).await;
        assert_eq!(res.body.as_ref(), bytes, "{url}");
        assert_eq!(res.headers["cache-control"], "public, max-age=86400");
        assert_eq!(
            res.headers["content-type"],
            if bytes == TALL {
                "image/png"
            } else {
                "image/webp"
            }
        );
        let head = request(&app, "HEAD", &url, &[]).await;
        assert!(head.body.is_empty());
        assert_eq!(head.headers["content-length"], bytes.len().to_string());
        assert_eq!(head.tag(), res.tag());
        assert_eq!(
            request(&app, "GET", &url, &[("if-none-match", res.tag())])
                .await
                .code,
            304
        );
        assert_eq!(
            request(&app, "GET", &url, &[("if-match", "\"stale\"")])
                .await
                .code,
            412
        );
    }
    let size = imagesize::blob_size(LARGE).expect("sharp result");
    assert_eq!((size.width, size.height), (1200, 2400));
    let first = cfg.cache_dir.join(format!("v3-{key}-400.webp"));
    fs::remove_file(&first)?;
    symlink(root.path().join("photos").join(path), &first)?;
    assert_eq!(get(&app, "/images/featured/tall.png?w=1").await.body, LARGE);
    let expired_url = webp_url("/images/featured/tall.png", 400, SMALL, id);
    assert!(page.text().contains(&expired_url.replace('&', "&amp;")));
    let fallback = get(&app, &expired_url).await;
    assert_eq!(fallback.body, LARGE);
    assert_eq!(fallback.headers["cache-control"], "no-store");
    let last = cfg.cache_dir.join(format!("v3-{key}-2000.webp"));
    fs::write(&last, vec![0; LARGE.len()])?;
    assert_eq!(get(&app, "/images/featured/tall.png?w=1").await.body, TALL);
    assert_eq!(get(&app, &expired_url).await.body, TALL);
    fs::write(
        dir.join("tall.png"),
        include_bytes!("../fixtures/rotated.png"),
    )?;
    assert_eq!(get(&app, &expired_url).await.code, 404);
    refresh(root.path(), &warm);
    assert_eq!(get(&app, &expired_url).await.code, 404);
    fs::remove_file(dir.join("tall.png"))?;
    refresh(root.path(), &warm);
    // The overwritten file no longer matches the producer's hash.
    assert_eq!(fs::read(last)?, vec![0; LARGE.len()]);
    assert!(index(&cfg).get(path).is_none());
    Ok(())
}

#[tokio::test]
async fn identical_portrait_sizes_share_one_file_and_keep_old_urls() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = "featured/tall.png";
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("tall.png"), TALL)?;
    let (cfg, state) = site(root.path());
    let mut manifest = index(&cfg);
    let photo = &mut manifest[path];
    let key = hash(&serde_json::to_vec(&("v3", path, &photo["source"]))?);
    let file = |w| format!("v3-{key}-{w}.webp");
    let mut variants = Vec::new();
    for w in [1200, 1600, 2000] {
        fs::write(cfg.cache_dir.join(file(w)), LARGE)?;
        variants.push(json!({
            "file":file(w),"hash":hash(LARGE),"bytes":LARGE.len(),"format":"webp","w":w
        }));
    }
    photo["variants"] = json!(variants);
    let lock = fs::File::open(&cfg.cache_dir)?;
    lock.lock()?;
    fs::write(
        cfg.cache_dir.join("manifest.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    // Another producer has staged the next size but hasn't published it.
    fs::write(cfg.cache_dir.join(file(2400)), LARGE)?;
    refresh(root.path(), &state);
    assert_eq!(index(&cfg), manifest);
    assert!(cfg.cache_dir.join(file(1600)).exists());
    lock.unlock()?;
    refresh(root.path(), &state);
    assert_eq!(index(&cfg)[path]["variants"], json!([variants[0]]));
    assert!(!cfg.cache_dir.join(file(1600)).exists());
    assert!(!cfg.cache_dir.join(file(2000)).exists());
    assert_eq!(fs::read(cfg.cache_dir.join(file(2400)))?, LARGE);
    assert_eq!(fs::read(dir.join("tall.png"))?, TALL);
    let (_, warm) = site(root.path());
    let app = router_with(warm);
    let url = format!("/images/{path}?w=2000&format=webp&hash={}", hash(LARGE));
    let response = get(&app, &url).await;
    assert_eq!(response.body, LARGE);
    assert_eq!(
        response.headers["cache-control"],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        get(&app, &format!("/images/{path}?original")).await.body,
        TALL
    );
    Ok(())
}

#[tokio::test]
async fn untrusted_manifest_cannot_select_or_prune_an_unrelated_file() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos");
    fs::create_dir(&dir)?;
    fs::write(dir.join("tall.png"), TALL)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let outside = root.path().join("keep.webp");
    fs::write(&outside, SMALL)?;
    let mut manifest = index(&cfg);
    let photo = &mut manifest["tall.png"];
    let key = hash(&serde_json::to_vec(&("v3", "tall.png", &photo["source"]))?);
    let cache_file = format!("v3-{key}-400.webp");
    fs::write(cfg.cache_dir.join(&cache_file), SMALL)?;
    photo["variants"] = json!([
        {"file":"../keep.webp","hash":hash(SMALL),"bytes":SMALL.len(),"w":400,"format":"webp"},
        {"file":cache_file,"hash":hash(LARGE),"bytes":SMALL.len(),"w":400,"format":"webp"}
    ]);
    let path = cfg.cache_dir.join("manifest.json");
    fs::write(&path, serde_json::to_vec(&manifest)?)?;
    refresh(root.path(), &state);
    assert_eq!(index(&cfg)["tall.png"]["variants"], json!([]));
    assert_eq!(get(&app, "/images/tall.png?w=400").await.body, TALL);
    fs::write(&path, serde_json::to_vec(&manifest)?)?;
    fs::remove_file(dir.join("tall.png"))?;
    refresh(root.path(), &state);
    assert_eq!(fs::read(outside)?, SMALL);
    assert_eq!(index(&cfg), json!({".v2-swept":true}));
    Ok(())
}

#[tokio::test]
async fn escaped_image_route_boundaries_cannot_take_the_preload() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("valid.jpg"), JPEG)?;
    fs::create_dir(root.path().join("config"))?;
    for auto in [false, true] {
        let mut photos = Vec::new();
        for prefix in ["images", "%69mages", "Images", "%49MAGES"] {
            for separator in ["%2F", "%2f", "%5C", "%5c"] {
                photos.push(json!({"src":format!("./{prefix}{separator}featured/hero%20image.gif"),"w":2,"h":1}));
            }
        }
        photos.push(json!({"src":"images/featured/valid.jpg","w":1,"h":1}));
        fs::write(
            root.path().join("config/content.json"),
            serde_json::to_vec(&json!({
                "autoScanFolders":auto,
                "categories":[
                    {"id":"featured","title":"Featured","layout":"film","photos":photos},
                    {"id":"film","title":"Film","layout":"film","photos":[
                        {"src":"assets/placeholders/tile-3.svg","placeholder":true,"w":2,"h":1,"alt":"Bundled"},
                        {"src":"images-old%2Ffeatured/other.jpg","w":2,"h":1,"alt":"Other"}
                    ]}
                ]
            }))?,
        )?;
        let (_, state) = site(root.path());
        let app = router_with(state);
        for invalid in &photos[..photos.len() - 1] {
            let src = invalid["src"].as_str().expect("path");
            assert_eq!(get(&app, &src[1..]).await.code, 404);
        }
        let page = get(&app, "/").await;
        let html = page.text();
        assert_eq!(
            html.matches("<figure").count(),
            1,
            "withhold malformed image routes, scan={auto}"
        );
        assert!(html.contains(r#"rel="preload" as="image" href="/images/featured/valid.jpg?v="#));
        assert_eq!(html.matches("/images/featured/valid.jpg?v=").count(), 3);
        let other = get(&app, "/film").await;
        assert!(other.text().contains(r#"alt="Bundled""#));
        assert!(
            other
                .text()
                .contains(r#"src="/images-old%2Ffeatured/other.jpg""#)
        );
    }
    Ok(())
}

#[tokio::test]
async fn backslashes_in_curated_image_routes_cannot_displace_the_preload() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("valid.jpg"), JPEG)?;
    fs::create_dir(root.path().join("config"))?;
    for auto in [false, true] {
        for prefix in ["images", "%69mages"] {
            let photos = [
                format!("./{prefix}/featured/bad%5Cname.jpg"),
                format!(r"./{prefix}/featured/bad\name.jpg"),
                "images/featured/valid.jpg".to_owned(),
            ]
            .map(|src| json!({"src":src,"w":1,"h":1}));
            fs::write(
                root.path().join("config/content.json"),
                serde_json::to_vec(&json!({
                    "autoScanFolders":auto,
                    "categories":[{"id":"featured","title":"Featured","layout":"film","photos":photos}]
                }))?,
            )?;
            let (_, state) = site(root.path());
            let app = router_with(state);
            let page = get(&app, "/").await;
            let html = page.text();
            assert_eq!(
                html.matches("<figure").count(),
                1,
                "reject both backslashes under {prefix}, scan={auto}"
            );
            assert!(
                html.contains(r#"rel="preload" as="image" href="/images/featured/valid.jpg?v="#)
            );
            assert!(html.contains(r#"src="/images/featured/valid.jpg?v="#));
            assert_eq!(html.matches("/images/featured/valid.jpg?v=").count(), 3);
        }
    }
    Ok(())
}

#[tokio::test]
async fn rejected_image_routes_do_not_take_the_tile_or_preload() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(".draft.jpg"), JPEG)?;
    fs::write(dir.join("next.jpg"), JPEG)?;
    fs::write(dir.join("50%.jpg"), JPEG)?;
    fs::create_dir(root.path().join("config"))?;
    for auto in [false, true] {
        for prefix in ["images", "%69mages"] {
            let photos = [
                ".draft.jpg",
                "%2edraft.jpg",
                "bad%FF.jpg",
                "bad%2Fpath.jpg",
                "50%.jpg",
                "next.jpg",
            ]
            .map(
                |name| json!({"src":format!("./{prefix}/featured/{name}"), "alt":name,"w":1,"h":1}),
            );
            fs::write(
                root.path().join("config/content.json"),
                serde_json::to_vec(&json!({
                    "autoScanFolders":auto,
                    "categories":[{"id":"featured","title":"Featured","layout":"film","photos":photos}]
                }))?,
            )?;
            let (_, state) = site(root.path());
            let app = router_with(state);
            let page = get(&app, "/").await;
            let html = page.text();
            assert_eq!(
                html.matches("<figure").count(),
                if auto { 2 } else { 1 },
                "reject invalid {prefix} routes before choosing a preload, scan={auto}"
            );
            // Both .draft.jpg and %2edraft.jpg share this suffix.
            assert!(!html.contains("draft.jpg"));
            assert!(!html.contains("bad%"));
            assert!(!html.contains("50%.jpg"));
            assert_eq!(
                html.matches("/images/featured/50%25.jpg?v=").count(),
                2 * usize::from(auto)
            );
            assert_eq!(get(&app, "/%69mages/featured/50%.jpg").await.code, 404);
            assert_eq!(get(&app, "/images/featured/50%25.jpg").await.body, JPEG);
            assert!(
                html.contains(r#"rel="preload" as="image" href="/images/featured/next.jpg?v="#)
            );
            assert!(html.contains(r#"src="/images/featured/next.jpg?v="#));
            assert!(html.contains(r#"alt="next.jpg" width="32" height="16""#));
            assert_eq!(
                get(&app, &format!("/{prefix}/featured/.draft.jpg"))
                    .await
                    .code,
                404
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn about_withholds_corrupt_portrait_but_keeps_direct_original() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/about");
    fs::create_dir_all(&dir)?;
    let path = dir.join("portrait.jpg");
    fs::write(&path, b"broken")?;
    let (_, state) = site(root.path());
    let app = router_with(state.clone());
    let page = get(&app, "/about").await;
    assert!(
        !page.text().contains("portrait.jpg"),
        "do not version a portrait without dimensions"
    );
    assert!(page.text().contains("/assets/tile-"));
    assert_eq!(
        get(&app, "/images/about/portrait.jpg").await.body.as_ref(),
        b"broken"
    );
    fs::write(path, JPEG)?;
    refresh(root.path(), &state);
    assert!(
        get(&app, "/about")
            .await
            .text()
            .contains("/images/about/portrait.jpg?v=")
    );
    Ok(())
}

#[tokio::test]
async fn encoded_image_route_matches_curated_tile_preload_and_download() -> std::io::Result<()> {
    let gif = include_bytes!("../fixtures/wide.gif");
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("hero image.gif"), gif)?;
    fs::create_dir(root.path().join("config"))?;
    for auto in [true, false] {
        fs::write(
            root.path().join("config/content.json"),
            serde_json::to_vec(&json!({
                "autoScanFolders":auto,
                "categories":[{"id":"featured","title":"Featured","layout":"film","photos":[{
                    "src":"./%69mages/featured/hero%20image.gif?w=400#crop",
                    "alt":"Hero","caption":"Keep this","w":99,"h":77
                }]}]
            }))?,
        )?;
        let (_, state) = site(root.path());
        let app = router_with(state);
        let page = get(&app, "/").await;
        let html = page.text();
        assert_eq!(html.matches("<figure").count(), 1);
        assert!(html.contains("<figcaption>Keep this</figcaption>"));
        assert!(html.contains(r#"alt="Hero" width="32" height="16""#));
        let prefix = "/images/featured/hero%20image.gif?w=400&amp;v=";
        let (query, _) = html
            .split_once(prefix)
            .expect("normalized image URL")
            .1
            .split_once("#crop\"")
            .expect("fragment after revision");
        let (revision, id) = query.split_once("&amp;photo=").expect("original ID");
        assert_eq!(id, first_photo_id(html));
        assert_eq!(revision.len(), 32);
        assert!(revision.bytes().all(|b| b.is_ascii_hexdigit()));
        let url = format!("{prefix}{query}#crop");
        assert!(html.contains(&format!(r#"rel="preload" as="image" href="{url}""#)));
        assert!(html.contains(&format!(r#"src="{url}""#)));
        assert_eq!(html.matches("hero%20image.gif").count(), 4);
        let canonical = format!("/images/featured/hero%20image.gif?w=400&v={revision}&photo={id}");
        for path in ["/%69mages/featured/hero%20image.gif?w=400", &canonical] {
            let response = get(&app, path).await;
            assert_eq!(response.code, 200);
            assert_eq!(response.headers["content-type"], "image/gif");
            assert_eq!(response.body.as_ref(), gif);
        }
        assert_eq!(
            get(&app, "/%69mages/featured/").await.body,
            get(&app, "/images/featured/").await.body
        );
        for path in [
            "/%2569mages/featured/hero%20image.gif",
            "/images%2Ffeatured/hero%20image.gif",
            "/%69mages/featured%2Fhero%20image.gif",
            "/%69mages/featured/hero%2520image.gif",
            "/%69mages/featured/%2e%2e/featured/hero%20image.gif",
        ] {
            assert_eq!(get(&app, path).await.code, 404, "{path}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn curated_content_and_explicit_portrait_survive_discovery() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    for name in ["10-last.jpg", "2-first.jpg", "1 me #.jpg"] {
        fs::write(dir.join(name), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("ABOUT_PHOTO", "film/1 me #.jpg");
    let (cfg, _) = startup_at(&env, root.path()).expect("config");
    fs::create_dir(&cfg.config_dir)?;
    for auto in [true, false] {
        let curated = dir.join("1 me #.jpg");
        fs::write(&curated, JPEG)?;
        fs::write(
            cfg.content_json(),
            serde_json::to_vec(&json!({
                "autoScanFolders": auto,
                "categories":[{"id":"film","title":"Film","layout":"film","photos":[
                    {"src":"images/film/1%20me%20%23.jpg","alt":"Curated","w":99,"h":77,"caption":"Custom","full":true}
                ]}]
            }))?,
        )?;
        let (_, content) = startup_at(&env, root.path()).expect("override");
        let state = AppState::new(&cfg, content.clone(), 2026)?;
        let app = router_with(state.clone());
        let about = get(&app, "/about").await;
        assert!(about.text().contains("/images/film/1%20me%20%23.jpg?v="));
        let page = get(&app, "/").await;
        assert_eq!(
            page.text().matches("<figure").count(),
            if auto { 3 } else { 1 }
        );
        assert!(page.text().contains("<figcaption>Custom</figcaption>"));
        assert!(
            page.text()
                .contains(r#"alt="Curated" width="32" height="16""#)
        );
        fs::write(curated, oriented(6))?;
        state.refresh(&cfg, content, 2026)?;
        let updated = get(&app, "/").await;
        assert_ne!(page.tag(), updated.tag());
        assert!(
            updated
                .text()
                .contains(r#"alt="Curated" width="16" height="32""#)
        );
        assert!(updated.text().contains("<figcaption>Custom</figcaption>"));
        let revision = |body: &str| {
            body.split("1%20me%20%23.jpg?v=")
                .nth(1)
                .expect("revision")
                .split('"')
                .next()
                .expect("versioned URL")
                .to_owned()
        };
        assert_ne!(revision(page.text()), revision(updated.text()));
        if auto {
            assert!(
                page.text().find("2-first").expect("first")
                    < page.text().find("10-last").expect("last")
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn invalid_bytes_in_the_legacy_model_do_not_become_file_aliases() -> std::io::Result<()> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let root = tempfile::tempdir()?;
    for folder in ["about", "film"] {
        let dir = root.path().join("photos").join(folder);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(OsStr::from_bytes(b"\xff.jpg")), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("SHOW_PLACEHOLDERS", "false");
    let (cfg, content) = startup_at(&env, root.path()).expect("model");
    assert_eq!(
        content.model["about"]["photo"],
        "images/about/%EF%BF%BD.jpg"
    );
    assert_eq!(content.model["categories"][0]["id"], "film");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    assert_eq!(get(&app, "/images/about/").await.text(), "[]");
    assert_eq!(get(&app, "/images/about/%EF%BF%BD.jpg").await.code, 404);
    Ok(())
}

async fn wait_for(app: &axum::Router, route: &str, needle: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !get(app, route).await.text().contains(needle) {
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("watch published change");
}

fn add_gallery(root: &Path, name: &str) -> std::io::Result<()> {
    let folder = root.join("photos").join(name);
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("sky.jpg"), JPEG)
}

async fn assert_draft_absent(app: &axum::Router) {
    for path in [
        "/",
        "/film",
        "/about",
        "/sitemap",
        "/sitemap.xml",
        "/images/",
    ] {
        let page = get(app, path).await;
        assert_eq!(page.code, 200, "{path}");
        for marker in ["Wildlife", "heron.png", "Private location"] {
            assert!(!page.text().contains(marker), "{path} includes {marker}");
        }
    }
    for path in [
        "/Wildlife",
        "/images/Wildlife",
        "/images/Wildlife/",
        "/images/Wildlife/heron.png",
        "/images/Wildlife/heron.png?original",
        "/images/Wildlife/heron.png?w=400&format=webp",
        "/images/Drafts/Wildlife/heron.png",
        "/images/%2E%2E/Drafts/Wildlife/heron.png",
    ] {
        assert_eq!(get(app, path).await.code, 404, "{path}");
    }
}

#[tokio::test]
async fn draft_gallery_is_public_only_while_in_photos() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    add_gallery(root.path(), "film")?;
    // A pre-existing public gallery with this name still publishes normally.
    add_gallery(root.path(), "Drafts")?;
    let draft = root.path().join("Drafts/Wildlife");
    let live = root.path().join("photos/Wildlife");
    fs::create_dir_all(&draft)?;
    fs::write(draft.join("heron.png"), TALL)?;
    fs::write(draft.join("description.txt"), "Private location")?;
    let mut env = Env::empty();
    env.set("GALLERIES", "auto")
        .set("HOME_PAGE", "covers")
        .set("SHOW_GALLERY_INTROS", "true")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let reload = || state.refresh(&cfg, content.clone(), 2026);
    let path = "Wildlife/heron.png";
    assert_draft_absent(&app).await;
    assert_eq!(get(&app, "/Drafts").await.code, 200);
    assert_eq!(get(&app, "/images/Drafts/sky.jpg").await.body, JPEG);
    assert!(index(&cfg).get(path).is_none());

    // Simulate the photographer publishing the finished folder.
    fs::rename(&draft, &live)?;
    reload()?;
    let key = cache_tall_webps(&cfg, path)?;
    reload()?;
    for url in ["/", "/sitemap", "/sitemap.xml", "/images/"] {
        assert!(get(&app, url).await.text().contains("Wildlife"), "{url}");
    }
    let listing = get(&app, "/images/Wildlife/").await;
    assert!(listing.text().contains("heron.png"));
    let gallery = get(&app, "/Wildlife").await;
    let (share, fragment) = photo_link(gallery.text(), 1)
        .split_once('#')
        .expect("share");
    let preview = get(&app, share).await;
    assert!(preview.text().contains("Private location"));
    assert!(preview.text().contains(
        r#"property="og:image" content="https://photos.example/images/Wildlife/heron.png"#
    ));
    let enquiry = format!("/contact?photo=Wildlife.{fragment}");
    let contact = get(&app, &enquiry).await;
    assert!(contact.text().contains("Wildlife · Photo 1"));
    let source = "/images/Wildlife/heron.png?original";
    let original = get(&app, source).await;
    assert_eq!(original.body, TALL);
    let id = fragment.strip_prefix("photo-").expect("photo ID");
    let url = webp_url("/images/Wildlife/heron.png", 400, SMALL, id);
    assert!(gallery.text().contains(&url.replace('&', "&amp;")));
    let cached = get(&app, &url).await;
    assert_eq!(cached.body, SMALL);
    assert_eq!(
        cached.headers["cache-control"],
        "public, max-age=31536000, immutable"
    );

    // Withdrawal must work even when another producer delays cache cleanup.
    let lock = fs::File::open(&cfg.cache_dir)?;
    lock.lock()?;
    fs::rename(&live, &draft)?;
    for refreshed in [false, true] {
        if refreshed {
            reload()?;
            assert_draft_absent(&app).await;
        }
        for (link, old) in [(source, &original), (&url, &cached), (share, &preview)] {
            let res = request(&app, "GET", link, &[("if-none-match", old.tag())]).await;
            assert_eq!(res.code, 404, "{link}");
            assert_eq!(request(&app, "HEAD", link, &[]).await.code, 404, "{link}");
        }
        let contact = get(&app, &enquiry).await;
        assert!(contact.text().contains("photo is unavailable"));
        assert!(!contact.text().contains(fragment));
    }
    let file = cfg.cache_dir.join(format!("v3-{key}-400.webp"));
    assert_eq!(fs::read(&file)?, SMALL);
    assert!(index(&cfg).get(path).is_some());
    lock.unlock()?;
    let restarted = router_with(AppState::new(&cfg, content, 2026)?);
    assert_draft_absent(&restarted).await;
    assert_eq!(get(&restarted, &url).await.code, 404);
    assert!(index(&cfg).get(path).is_none());
    assert!(!file.exists());
    assert_eq!(fs::read(draft.join("heron.png"))?, TALL);
    Ok(())
}

#[tokio::test]
async fn explicit_links_cannot_publish_a_sibling_draft() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    add_gallery(root.path(), "film")?;
    let draft = root.path().join("Drafts/Wildlife");
    fs::create_dir_all(&draft)?;
    fs::write(draft.join("heron.png"), TALL)?;
    symlink(&draft, root.path().join("photos/Wildlife"))?;
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/content.json"),
        r#"{"autoScanFolders":false,"categories":[
            {"id":"film","title":"Film","layout":"film","photos":[
                {"src":"images/Wildlife/heron.png","alt":"Private location","w":1,"h":1},
                {"src":"images/film/sky.jpg","w":1,"h":1}
            ]}
        ]}"#,
    )?;
    let mut env = Env::empty();
    env.set("ABOUT_PHOTO", "Wildlife/heron.png")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    assert_draft_absent(&app).await;
    assert!(get(&app, "/film").await.text().contains("sky.jpg"));
    assert!(index(&cfg).get("Wildlife/heron.png").is_none());
    Ok(())
}

#[tokio::test]
async fn gallery_intro_follows_the_discovered_folder_and_text_only_edits() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    add_gallery(root.path(), "Night Walks")?;
    let dir = root.path().join("photos/Night Walks");
    let file = dir.join("description.txt");
    fs::create_dir(root.path().join("photos/Night-Walks"))?;
    fs::write(
        root.path().join("photos/Night-Walks/description.txt"),
        "PRIVATE",
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "auto")
        .set("SHOW_GALLERY_INTROS", "true")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let watch = tokio::spawn(state.watch(cfg)?);
    let before = get(&app, "/Night-Walks").await;
    assert!(!before.text().contains("PRIVATE"));
    fs::write(&file, "\u{feff}  Café <script> & \"one\"\n")?;
    wait_for(&app, "/", "Café &lt;script&gt;").await;
    let page = get(&app, "/Night-Walks").await;
    let escaped = "Café &lt;script&gt; &amp; &quot;one&quot;";
    for prefix in [
        r#"<p class="intro__description">"#,
        r#"name="description" content=""#,
        r#"property="og:description" content=""#,
    ] {
        assert!(page.text().contains(&format!("{prefix}{escaped}")));
    }
    assert!(!page.text().contains("Café <script>"));
    assert!(
        !get(&app, "/images/Night%20Walks/")
            .await
            .text()
            .contains("Café")
    );
    for path in [
        "/images/Night%20Walks/description.txt",
        "/images/Night%20Walks/description%2Etxt?original",
    ] {
        assert_eq!(get(&app, path).await.code, 404);
    }
    fs::write(&file, "\u{feff}  Café <script> & \"two\"\n")?;
    wait_for(&app, "/index.html", "&quot;two&quot;").await;
    assert_ne!(page.tag(), get(&app, "/").await.tag());
    fs::remove_file(file)?;
    wait_for(&app, "/", "Night Walks photography").await;
    assert_eq!(get(&app, "/Night-Walks").await.body, before.body);
    watch.abort();
    Ok(())
}

#[tokio::test]
async fn gallery_intro_is_optional_bounded_and_never_follows_links() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    add_gallery(root.path(), "fauna")?;
    let dir = root.path().join("photos/fauna");
    let file = dir.join("description.txt");
    let limit = "é".repeat(1024);
    fs::write(&file, &limit)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "fauna")
        .set("GALLERY_FAUNA_TAGLINE", "Winter light");
    let (mut cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let original = get(&app, "/").await;
    assert!(!original.text().contains(&limit));
    cfg.show_gallery_intros = true;
    let reload = || state.refresh(&cfg, content.clone(), 2026);
    reload()?;
    let page = get(&app, "/").await;
    assert!(page.text().contains(&limit));
    assert!(page.text().contains("“Winter light”"));
    for invalid in [b" \r\n".as_slice(), b"bad\xff", b"bad\0", &[b'x'; 2049]] {
        fs::write(&file, invalid)?;
        reload()?;
        assert_eq!(get(&app, "/").await.tag(), original.tag());
    }
    fs::remove_file(&file)?;
    let private = root.path().join("private");
    fs::write(&private, "PRIVATE")?;
    symlink(private, &file)?;
    reload()?;
    assert_eq!(get(&app, "/").await.tag(), original.tag());
    fs::remove_file(&file)?;
    fs::write(&file, "PRIVATE")?;
    fs::remove_file(dir.join("sky.jpg"))?;
    reload()?;
    assert!(!get(&app, "/").await.text().contains("PRIVATE"));
    Ok(())
}

#[tokio::test]
async fn gallery_intro_requires_more_than_a_local_placeholder() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("stand-in.jpg"), JPEG)?;
    fs::write(dir.join("description.txt"), "Winter rolls")?;
    let mut env = Env::empty();
    env.set("SHOW_GALLERY_INTROS", "true")
        .set("PUBLIC_URL", "https://photos.example");
    fs::create_dir(root.path().join("config"))?;
    for scan in [false, true] {
        fs::write(
            root.path().join("config/content.json"),
            json!({"autoScanFolders":scan,"categories":[{
                "id":"film","title":"Film","layout":"film","photos":[
                    {"src":"images/film/stand-in.jpg","w":2,"h":1,"placeholder":true}
                ]
            }]})
            .to_string(),
        )?;
        let (cfg, mut content) = startup_at(&env, root.path()).expect("config");
        let state = AppState::new(&cfg, content.clone(), 2026)?;
        let app = router_with(state.clone());
        let before = get(&app, "/film").await;
        assert!(before.text().contains("images/film/stand-in.jpg"));
        assert!(!before.text().contains("Winter rolls"));

        fs::write(dir.join("real.jpg"), JPEG)?;
        if !scan {
            content.model["categories"][0]["photos"]
                .as_array_mut()
                .expect("curated photos")
                .push(json!({"src":"images/film/real.jpg","w":2,"h":1}));
        }
        state.refresh(&cfg, content.clone(), 2026)?;
        let page = get(&app, "/film").await;
        for expected in [
            r#"<p class="intro__description">Winter rolls</p>"#,
            r#"name="description" content="Winter rolls""#,
            r#"property="og:description" content="Winter rolls""#,
        ] {
            assert!(page.text().contains(expected), "{expected}");
        }
        fs::remove_file(dir.join("real.jpg"))?;
        state.refresh(&cfg, content, 2026)?;
        let after = get(&app, "/film").await;
        assert!(!after.text().contains("Winter rolls"));
        assert_eq!(after.tag(), before.tag());
    }
    Ok(())
}

#[tokio::test]
async fn gallery_intro_respects_curated_photos_and_authored_descriptions() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    for folder in ["coast", "night", "dawn", "other"] {
        add_gallery(root.path(), folder)?;
        fs::write(
            root.path()
                .join("photos")
                .join(folder)
                .join("description.txt"),
            format!("Text from {folder}"),
        )?;
    }
    let photo = |id: &str| json!({"src": format!("images/{id}/sky.jpg"), "w": 1, "h": 1});
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/content.json"),
        json!({"autoScanFolders":false,"categories":[
            {"id":"coast","title":"Sea","layout":"film","photos":[photo("coast")]},
            {"id":"night","title":"Stars","layout":"film","photos":[photo("night")],
             "description":"Authored text"},
            {"id":"dawn","title":"Sunrise","layout":"film","photos":[photo("dawn")],
             "description":""},
            {"id":"other","title":"More","layout":"film","photos":[photo("coast")]}
        ]})
        .to_string(),
    )?;
    let mut env = Env::empty();
    env.set("SHOW_GALLERY_INTROS", "true");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    assert!(get(&app, "/coast").await.text().contains("Text from coast"));
    let night = get(&app, "/night").await;
    assert!(
        night
            .text()
            .contains(r#"name="description" content="Authored text""#)
    );
    for path in ["/night", "/dawn", "/other"] {
        assert!(!get(&app, path).await.text().contains("Text from"));
    }
    Ok(())
}

#[tokio::test]
async fn smart_layouts_follow_ready_photos_and_preserve_order_and_links() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/Street Photos");
    fs::create_dir_all(&dir)?;
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        fs::write(dir.join(name), oriented(6))?;
    }
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/appearance.json"),
        r#"{"galleries":[{"id":"Street-Photos","photoOrder":["c.jpg","a.jpg"]}]}"#,
    )?;
    fs::write(root.path().join("config/content.json"), r#"{"name":"Sky"}"#)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "auto")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, model, 2026)?;
    let app = router_with(state.clone());
    let route = "/Street-Photos";
    let usual = get(&app, route).await;
    assert!(usual.text().contains(r#"class="book featured""#));
    assert!(viewer_src(usual.text()).contains("/c.jpg?"));

    let (cfg, model) = startup_at(env.set("SMART_LAYOUTS", "true"), root.path()).expect("smart");
    state.refresh(&cfg, model.clone(), 2026)?;
    let smart = get(&app, route).await;
    assert!(smart.text().contains(r#"class="book people""#));
    for n in 1..=3 {
        assert_eq!(photo_link(smart.text(), n), photo_link(usual.text(), n));
    }
    fs::remove_file(dir.join("b.jpg"))?;
    state.refresh(&cfg, model, 2026)?;
    let small = get(&app, route).await;
    assert!(small.text().contains(r#"class="book featured""#));
    assert_eq!(photo_link(small.text(), 1), photo_link(usual.text(), 1));
    Ok(())
}

#[tokio::test]
async fn smart_layouts_respect_built_in_flags_and_authored_layouts() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    for id in ["urban", "film", "featured"] {
        let dir = root.path().join("photos").join(id);
        fs::create_dir_all(&dir)?;
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            fs::write(dir.join(name), JPEG)?;
        }
    }
    fs::write(root.path().join("photos/film/d--feature.jpg"), JPEG)?;
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    fs::write(
        config.join("appearance.json"),
        r#"{"galleries":[{"id":"urban","layout":"people"}]}"#,
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "featured,film,urban")
        .set("SMART_LAYOUTS", "true");
    let app = || {
        let (cfg, model) = startup_at(&env, root.path()).expect("config");
        AppState::new(&cfg, model, 2026).map(router_with)
    };
    let automatic = app()?;
    for (path, class) in [
        ("/featured", "book landscape"),
        ("/film", "print"),
        ("/urban", "book people"),
    ] {
        let page = get(&automatic, path).await;
        assert!(
            page.text().contains(&format!("class=\"{class}\"")),
            "{path}"
        );
    }
    fs::write(
        config.join("content.json"),
        r#"{"categories":[{"id":"featured","title":"Sea","layout":"featured","photos":[]}]}"#,
    )?;
    let curated = get(&app()?, "/featured").await;
    assert!(curated.text().contains(r#"class="book featured""#));
    assert_eq!(curated.text().matches(r#"class="shot""#).count(), 3);
    Ok(())
}

#[tokio::test]
async fn auto_galleries_require_opt_in_and_respect_curated_content() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    for folder in ["Wildlife", "film", "featured", "urban"] {
        add_gallery(root.path(), folder)?;
    }
    let mut env = Env::empty();
    let (cfg, content) = startup_at(&env, root.path()).expect("defaults");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let refresh = |env: &Env| {
        let (cfg, content) = startup_at(env, root.path()).expect("config");
        state.refresh(&cfg, content, 2026)
    };
    for value in ["", "unknown", "film,auto,featured"] {
        refresh(env.set("GALLERIES", value))?;
        assert_eq!(get(&app, "/Wildlife").await.code, 404);
        assert!(!get(&app, "/sitemap").await.text().contains("Wildlife"));
    }
    assert_eq!(get(&app, "/").await.body, get(&app, "/film").await.body);
    assert_eq!(get(&app, "/urban").await.code, 404);
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    let file = config.join("content.json");
    fs::write(
        &file,
        r#"{"categories":[{"id":"urban","title":"City","layout":"urban","photos":[]}]}"#,
    )?;
    refresh(env.set("GALLERIES", "auto"))?;
    assert!(get(&app, "/").await.text().contains("images/urban/sky.jpg"));
    assert_eq!(get(&app, "/Wildlife").await.code, 404);
    assert_eq!(get(&app, "/featured").await.code, 404);
    fs::write(&file, r#"{"autoScanFolders":false}"#)?;
    refresh(&env)?;
    assert_eq!(get(&app, "/Wildlife").await.code, 404);
    assert!(!get(&app, "/urban").await.text().contains("sky.jpg"));
    fs::write(file, r#"{"name":"Photographer"}"#)?;
    refresh(env.set("GALLERY_FEATURED_TITLE", "Highlights"))?;
    let home = get(&app, "/").await;
    assert!(home.text().contains("Highlights"));
    assert_eq!(home.body, get(&app, "/featured").await.body);
    assert_eq!(get(&app, "/Wildlife").await.code, 200);
    Ok(())
}

#[tokio::test]
async fn auto_galleries_use_only_ready_top_level_photos() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let photos = root.path().join("photos");
    for name in [
        "Wildlife",
        "Street Photography",
        "Iceland 2026",
        "東京",
        "about",
        "Contact",
        "healthz",
        "sitemap",
        "assets",
        "images",
        "api",
        "photo",
        "thanks",
        "index.html",
        ".private",
        "_drafts",
        "@eaDir",
        "$RECYCLE.BIN",
        "System Volume Information",
        "#recycle",
        "__MACOSX",
        "Nested/Child",
    ] {
        add_gallery(root.path(), name)?;
    }
    fs::create_dir(photos.join("Empty"))?;
    fs::create_dir(photos.join("Broken"))?;
    fs::write(photos.join("Broken/bad.jpg"), b"bad")?;
    symlink(photos.join("Wildlife"), photos.join("Alias"))?;
    symlink(
        photos.join("Wildlife/sky.jpg"),
        photos.join("Empty/alias.jpg"),
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", " auto ")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let map = get(&app, "/sitemap").await;
    let covers: Vec<_> = map
        .text()
        .split("class=\"cover\" href=\"/")
        .skip(1)
        .map(|link| link.split_once('"').expect("cover").0)
        .collect();
    assert_eq!(covers.len(), 4, "{covers:?}");
    assert_eq!(
        covers[..3],
        ["Iceland-2026", "Street-Photography", "Wildlife"]
    );
    assert!(covers[3].starts_with("gallery--"));
    assert!(
        get(&app, &format!("/{}", covers[3]))
            .await
            .text()
            .contains("東京")
    );
    assert!(map.text().contains("images/Street%20Photography/sky.jpg"));
    assert!(
        get(&app, "/about")
            .await
            .text()
            .contains("images/about/sky.jpg")
    );
    let street = get(&app, "/Street-Photography").await;
    assert!(street.text().contains("Street Photography</h1>"));
    assert!(street.text().contains("class=\"book featured\""));
    assert!(street.text().contains("href=\"/Wildlife\""));
    Ok(())
}

#[tokio::test]
async fn auto_galleries_keep_stable_routes_when_names_collide() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    add_gallery(root.path(), "Street Photography")?;
    let mut env = Env::empty();
    env.set("GALLERIES", "auto")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let street = get(&app, "/Street-Photography").await;
    let key = street
        .text()
        .split_once("data-key=\"")
        .expect("favourite")
        .1
        .split_once('"')
        .expect("key")
        .0;
    assert!(key.starts_with("Street-Photography.photo-"));
    let share = format!("/photo/{key}");
    add_gallery(root.path(), "Street-Photography")?;
    add_gallery(root.path(), "Street Photography (2)")?;
    state.refresh(&cfg, content.clone(), 2026)?;
    let xml = get(&app, "/sitemap.xml").await;
    assert_eq!(xml.text().matches("<image:loc>").count(), 3);
    let map = get(&app, "/sitemap").await;
    assert!(map.text().contains("/Street-Photography--"));
    // A literal folder name can match a generated label.
    let labels = map.text().to_uppercase();
    assert_eq!(
        labels
            .matches("<SPAN>STREET PHOTOGRAPHY (2)</SPAN>")
            .count(),
        1
    );
    let shared = get(&app, &share).await;
    assert!(
        shared
            .text()
            .contains("images/Street%20Photography/sky.jpg")
    );
    assert!(!shared.text().contains("images/Street-Photography/sky.jpg"));
    fs::remove_dir_all(cfg.photos_dir.join("Street Photography"))?;
    state.refresh(&cfg, content, 2026)?;
    assert_eq!(get(&app, &share).await.code, 404);
    assert_eq!(get(&app, "/Street-Photography").await.code, 404);
    assert!(
        get(&app, "/sitemap")
            .await
            .text()
            .contains("/Street-Photography--")
    );
    Ok(())
}

#[tokio::test]
async fn auto_galleries_follow_folder_drops_and_removals() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("photos"))?;
    let mut env = Env::empty();
    env.set("GALLERIES", "auto");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let watch = tokio::spawn(state.watch(cfg)?);
    assert!(get(&app, "/").await.text().contains("Placeholder"));
    add_gallery(root.path(), "Wildlife")?;
    wait_for(&app, "/sitemap", "href=\"/Wildlife\"").await;
    assert!(
        get(&app, "/")
            .await
            .text()
            .contains("images/Wildlife/sky.jpg")
    );
    fs::remove_dir_all(root.path().join("photos/Wildlife"))?;
    wait_for(&app, "/sitemap", "href=\"/featured\"").await;
    assert_eq!(get(&app, "/Wildlife").await.code, 404);
    watch.abort();
    Ok(())
}

#[tokio::test]
async fn an_open_copy_cannot_become_the_preload_while_another_drop_publishes() -> std::io::Result<()>
{
    use std::io::Write;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let task = tokio::spawn(state.watch(cfg.clone())?);
    // Registration and the initial rebuild both precede this listing.
    fs::write(dir.join("ready.txt"), "ready")?;
    wait_for(&app, "/images/featured/", "ready.txt").await;
    let (prefix, rest) = JPEG.split_at(JPEG.len() - 8);
    assert!(
        imagesize::blob_size(prefix).is_ok(),
        "the prefix alone has dimensions"
    );
    let mut copy = fs::File::create(dir.join("1-incoming.jpg"))?;
    copy.write_all(prefix)?;
    fs::write(dir.join(".tmp"), JPEG)?;
    fs::rename(dir.join(".tmp"), dir.join("2-complete.jpg"))?;
    wait_for(&app, "/", "2-complete.jpg").await;
    tokio::time::sleep(std::time::Duration::from_millis(1300)).await;
    let page = get(&app, "/").await;
    assert!(!page.text().contains("1-incoming.jpg"));
    assert!(index(&cfg).get("featured/1-incoming.jpg").is_none());
    copy.write_all(rest)?;
    drop(copy);
    wait_for(&app, "/", "1-incoming.jpg").await;
    let page = get(&app, "/").await;
    assert_eq!(
        page.text().matches("1-incoming.jpg").count(),
        4,
        "preload, gallery, metadata and viewer"
    );
    assert_eq!(
        get(&app, "/images/featured/1-incoming.jpg").await.body,
        JPEG
    );
    task.abort();
    let _ = task.await;
    Ok(())
}

#[tokio::test]
async fn moved_gallery_checks_each_original_before_publication() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let task = tokio::spawn(state.watch(cfg.clone())?);
    let incoming = root.path().join("staged");
    fs::create_dir(&incoming)?;
    let avif = two_media_boxes();
    fs::write(incoming.join("400.webp"), SMALL)?;
    fs::write(incoming.join("multiple.avif"), &avif)?;
    fs::write(incoming.join("partial.avif"), &avif[..avif.len() - 1])?;
    fs::write(incoming.join("wide.jpeg"), JPEG)?;
    fs::rename(incoming, dir)?;
    wait_for(&app, "/", "wide.jpeg?v=").await;
    wait_for(&app, "/", "400.webp?v=").await;
    wait_for(&app, "/", "multiple.avif?w=400&amp;format=webp").await;
    assert_eq!(get(&app, "/images/featured/multiple.avif").await.body, avif);
    let page = get(&app, "/").await;
    let disk = index(&cfg);
    assert_eq!(
        page.text().matches("400.webp?v=").count(),
        3,
        "preload, gallery and viewer"
    );
    assert_eq!(disk["featured/400.webp"]["width"], 400);
    assert_eq!(disk["featured/400.webp"]["height"], 800);
    assert_eq!(get(&app, "/images/featured/400.webp").await.body, SMALL);
    assert!(!page.text().contains("partial.avif"));
    assert!(disk.get("featured/partial.avif").is_none());
    assert!(!page.text().contains("multiple.avif?original"));
    assert_eq!(disk["featured/multiple.avif"]["width"], 32);
    assert_eq!(disk["featured/multiple.avif"]["height"], 16);
    task.abort();
    let _ = task.await;
    Ok(())
}

#[tokio::test]
async fn moving_an_open_copy_out_cannot_block_a_replacement_gallery() -> std::io::Result<()> {
    use std::io::Write;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let task = tokio::spawn(state.watch(cfg)?);
    fs::write(dir.join("ready.txt"), "ready")?;
    wait_for(&app, "/images/featured/", "ready.txt").await;
    let mut copy = fs::File::create(dir.join("1.jpg"))?;
    copy.write_all(&JPEG[..JPEG.len() - 8])?;
    wait_for(&app, "/images/featured/", "1.jpg").await;
    assert!(!get(&app, "/").await.text().contains("1.jpg"));
    let replacement = root.path().join("replacement");
    fs::create_dir(&replacement)?;
    fs::write(replacement.join("1.jpg"), oriented(6))?;
    fs::rename(&dir, root.path().join("offline"))?;
    fs::rename(replacement, &dir)?;
    wait_for(&app, "/", "1.jpg?v=").await;
    assert_eq!(get(&app, "/images/featured/1.jpg").await.body, oriented(6));
    drop(copy);
    task.abort();
    let _ = task.await;
    Ok(())
}

#[tokio::test]
async fn curated_overwrite_is_withheld_until_close_even_with_scan_disabled() -> std::io::Result<()>
{
    let bytes = with_thumbnail();
    let pause = bytes.len() - JPEG.len() + 2;
    assert!(bytes[..pause].ends_with(&[255, 217]));
    check_curated_overwrite("jpg", JPEG, &bytes, pause, false, (16, 32)).await
}

#[tokio::test]
async fn gif_palette_trailer_during_curated_overwrite_keeps_warm_cache() -> std::io::Result<()> {
    let original = include_bytes!("../fixtures/wide.gif");
    let mut replacement = *original;
    replacement[18] = 59;
    check_curated_overwrite("gif", original, &replacement, 19, false, (32, 16)).await
}

#[tokio::test]
async fn presized_webp_during_curated_overwrite_keeps_warm_cache() -> std::io::Result<()> {
    let original = include_bytes!("../fixtures/lossy.webp");
    let replacement = include_bytes!("../fixtures/lossless.webp");
    assert_eq!(replacement.len(), 38);
    for pause in [20, 21, 22] {
        check_curated_overwrite("webp", original, replacement, pause, true, (32, 16)).await?;
    }
    Ok(())
}

async fn check_curated_overwrite(
    extension: &str,
    original: &[u8],
    replacement: &[u8],
    pause: usize,
    presized: bool,
    (width, height): (u32, u32),
) -> std::io::Result<()> {
    use std::io::Write;
    let name = format!("featured/1 me.{extension}");
    let url = format!("/images/featured/1%20me.{extension}");
    let versioned = format!("{url}?v=");
    for auto in [true, false] {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("photos/featured");
        fs::create_dir_all(&dir)?;
        let path = root.path().join("photos").join(&name);
        fs::write(&path, original)?;
        fs::create_dir(root.path().join("config"))?;
        fs::write(
            root.path().join("config/content.json"),
            serde_json::to_vec(&json!({
                "autoScanFolders":auto,
                "categories":[{"id":"featured","title":"Featured","layout":"film","photos":[
                    {"src":format!(".{url}"),"alt":"Custom","caption":"Keep this","w":99,"h":77}
                ]}]
            }))?,
        )?;
        let (cfg, state) = site(root.path());
        let mut manifest = index(&cfg);
        let photo = &mut manifest[&name];
        let key = hash(&serde_json::to_vec(&("v3", &name, &photo["source"]))?);
        let file = format!("v3-{key}-1600.webp");
        let data = include_bytes!("../fixtures/lossy.webp");
        fs::write(cfg.cache_dir.join(&file), data)?;
        photo["variants"] =
            json!([{"file":file,"hash":hash(data),"bytes":data.len(),"format":"webp","w":1600}]);
        fs::write(
            cfg.cache_dir.join("manifest.json"),
            serde_json::to_vec(&manifest)?,
        )?;
        refresh(root.path(), &state);
        let app = router_with(state.clone());
        let task = tokio::spawn(state.watch(cfg.clone())?);
        fs::write(dir.join("ready.txt"), "ready")?;
        wait_for(&app, "/images/featured/", "ready.txt").await;
        let initial = get(&app, "/").await;
        // The warm preload and both pictures share a typed candidate.
        let initial_html = initial.text();
        let webp = webp_url(&url, 1600, data, first_photo_id(initial_html));
        let candidate = format!("{} 32w", webp.replace('&', "&amp;"));
        let preload = format!("imagesrcset=\"{candidate}\"");
        let source = format!(" srcset=\"{candidate}\"");
        assert!(initial_html.contains(&preload));
        assert_eq!(initial_html.matches(&source).count(), 2);
        assert!(
            initial
                .text()
                .contains(r#"alt="Custom" width="32" height="16""#)
        );
        assert_eq!(initial.text().matches("<figure").count(), 1);
        assert_eq!(get(&app, &url).await.body.as_ref(), data);
        let (start, end) = replacement.split_at(pause);
        let mut writer = fs::File::create(path)?;
        let mut current = start.to_vec();
        if presized {
            writer.set_len(replacement.len() as u64)?;
            current.resize(replacement.len(), 0);
        }
        writer.write_all(start)?;
        fs::write(dir.join("sibling.jpg"), JPEG)?;
        wait_for(&app, "/images/featured/", "sibling.jpg").await;
        tokio::time::sleep(std::time::Duration::from_millis(1700)).await;
        // Force another scan after the quiet interval, even on busy runners.
        fs::write(dir.join("after-pause.txt"), "published")?;
        wait_for(&app, "/images/featured/", "after-pause.txt").await;
        let partial = get(&app, "/").await;
        assert!(!partial.text().contains("1%20me."));
        assert!(!partial.text().contains("Keep this"));
        assert_eq!(index(&cfg)[&name], manifest[&name]);
        assert_eq!(fs::read(cfg.cache_dir.join(&file))?, data);
        assert_eq!(partial.text().contains("sibling.jpg"), auto);
        assert_eq!(get(&app, &url).await.body, current);
        writer.write_all(end)?;
        drop(writer);
        wait_for(&app, "/", &versioned).await;
        let complete = get(&app, "/").await;
        assert_ne!(initial.tag(), complete.tag());
        assert_eq!(complete.text().matches(&versioned).count(), 3);
        assert_eq!(
            complete.text().matches("<figure").count(),
            if auto { 2 } else { 1 }
        );
        assert!(!cfg.cache_dir.join(&file).exists());
        assert!(
            complete
                .text()
                .contains("<figcaption>Keep this</figcaption>")
        );
        assert!(complete.text().contains(&format!(
            r#"alt="Custom" width="{width}" height="{height}""#
        )));
        assert_eq!(get(&app, &url).await.body, replacement);
        task.abort();
        let _ = task.await;
    }
    Ok(())
}

#[tokio::test]
async fn producer_unlock_needs_no_second_notification() -> std::io::Result<()> {
    use std::time::Duration;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    let path = "featured/tall.png";
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("tall.png"), TALL)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let mut manifest = index(&cfg);
    let photo = &mut manifest[path];
    let key = hash(&serde_json::to_vec(&("v3", path, &photo["source"]))?);
    let file = format!("v3-{key}-400.webp");
    fs::write(cfg.cache_dir.join(&file), SMALL)?;
    photo["variants"] =
        json!([{"file":file,"w":400,"hash":hash(SMALL),"bytes":SMALL.len(),"format":"webp"}]);
    // The external producer owns the slot before the background queue starts.
    let lock = fs::File::open(&cfg.cache_dir)?;
    lock.lock()?;
    let task = tokio::spawn(state.watch(cfg.clone())?);
    fs::write(dir.join("ready.txt"), "ready")?;
    wait_for(&app, "/images/featured/", "ready.txt").await;
    let old = get(&app, "/").await;
    let staged = root.path().join("next");
    fs::write(&staged, serde_json::to_vec(&manifest)?)?;
    fs::rename(staged, cfg.cache_dir.join("manifest.json"))?;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(old.tag(), get(&app, "/").await.tag());
    lock.unlock()?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while old.tag() == get(&app, "/").await.tag() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("publish after unlock before the 30-second poll");
    assert_eq!(
        get(&app, "/images/featured/tall.png?w=400").await.body,
        SMALL
    );
    task.abort();
    let _ = task.await;
    Ok(())
}

async fn first_frame(app: &axum::Router, url: &str, bytes: &[u8]) -> axum::body::Body {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let response = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .uri(url)
                .body(axum::body::Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-length"],
        bytes.len().to_string()
    );
    let mut body = response.into_body();
    let first = body
        .frame()
        .await
        .expect("first")
        .expect("read")
        .into_data()
        .expect("data");
    assert_eq!(first.len(), 128 * 1024);
    assert_eq!(first.as_ref(), &bytes[..first.len()]);
    body
}

#[tokio::test]
async fn streamed_original_survives_atomic_replacement() -> std::io::Result<()> {
    use http_body_util::BodyExt;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let mut bytes = JPEG.to_vec();
    bytes.resize(300_000, 42);
    fs::write(dir.join("one.jpg"), &bytes)?;
    let (_, state) = site(root.path());
    let app = router_with(state);
    let url = "/images/featured/one.jpg";
    let body = first_frame(&app, url, &bytes).await;
    fs::write(dir.join("next"), JPEG)?;
    fs::rename(dir.join("next"), dir.join("one.jpg"))?;
    let tail = body
        .collect()
        .await
        .expect("finish the detached original")
        .to_bytes();
    assert_eq!(tail.as_ref(), &bytes[128 * 1024..]);
    assert_eq!(get(&app, url).await.body, JPEG);
    Ok(())
}

#[tokio::test]
async fn streamed_derivative_survives_pruning() -> std::io::Result<()> {
    use http_body_util::BodyExt;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("one.jpg"), JPEG)?;
    let (cfg, state) = site(root.path());
    let mut manifest = index(&cfg);
    let name = "featured/one.jpg";
    let photo = &mut manifest[name];
    let key = hash(&serde_json::to_vec(&("v3", name, &photo["source"]))?);
    let file = format!("v3-{key}-400.webp");
    let mut bytes = include_bytes!("../fixtures/lossless.webp").to_vec();
    bytes.extend(b"JUNK");
    bytes.extend(300_000_u32.to_le_bytes());
    bytes.resize(bytes.len() + 300_000, 42);
    let len = u32::try_from(bytes.len() - 8).expect("fixture length");
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    fs::write(cfg.cache_dir.join(&file), &bytes)?;
    photo["variants"] =
        json!([{"file":file,"hash":hash(&bytes),"bytes":bytes.len(),"format":"webp","w":400}]);
    fs::write(
        cfg.cache_dir.join("manifest.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    refresh(root.path(), &state);
    let app = router_with(state.clone());
    let body = first_frame(&app, "/images/featured/one.jpg?w=400", &bytes).await;
    fs::remove_file(dir.join("one.jpg"))?;
    refresh(root.path(), &state);
    assert!(!cfg.cache_dir.join(file).exists());
    let tail = body
        .collect()
        .await
        .expect("finish the pruned derivative")
        .to_bytes();
    assert_eq!(tail.as_ref(), &bytes[128 * 1024..]);
    Ok(())
}

#[tokio::test]
async fn streamed_original_rejects_restored_mtime_edits_even_across_unlink() -> std::io::Result<()>
{
    use http_body_util::BodyExt;
    use std::os::unix::fs::FileExt;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let mut bytes = JPEG.to_vec();
    bytes.resize(300_000, 42);
    let path = dir.join("one.jpg");
    for detach in [None, Some(false), Some(true)] {
        fs::write(&path, &bytes)?;
        let writer = fs::OpenOptions::new().write(true).open(&path)?;
        let modified = writer.metadata()?.modified()?;
        let (_, state) = site(root.path());
        let app = router_with(state);
        let mut body = first_frame(&app, "/images/featured/one.jpg", &bytes).await;
        if detach == Some(true) {
            fs::remove_file(&path)?;
        }
        writer.write_all_at(b"changed", 150_000)?;
        writer.set_modified(modified)?;
        if detach == Some(false) {
            fs::remove_file(&path)?;
        }
        assert!(
            body.frame().await.expect("next frame").is_err(),
            "an edited chunk must never be emitted, unlink before edit {detach:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn watcher_publishes_only_finished_variants_and_repairs_a_missing_rung() -> std::io::Result<()>
{
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let path = "featured/edge.png";
    let mut image = Vec::new();
    let mut encoder = PngEncoder::new(&mut image);
    let mut exif = oriented(6)[12..38].to_vec();
    exif.extend_from_slice(b"PrivateGPSMarker");
    encoder.set_exif_metadata(exif).expect("PNG EXIF");
    let pixels = image::RgbaImage::from_fn(16, 420, |x, _| {
        image::Rgba([255, 0, 0, u8::try_from(x * 17).expect("alpha")])
    });
    encoder
        .write_image(&pixels, 16, 420, image::ExtendedColorType::Rgba8)
        .expect("PNG");
    fs::write(dir.join("edge.png"), &image)?;
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let cold = get(&app, "/").await;
    assert!(!cold.text().contains("imagesrcset="));
    assert_eq!(
        get(&app, "/images/featured/edge.png?w=400")
            .await
            .body
            .as_ref(),
        image
    );
    assert_eq!(index(&cfg)[path]["variants"], json!([]));
    let watch = tokio::spawn(state.watch(cfg.clone())?);
    wait_for(&app, "/", "format=webp").await;
    wait_for(&app, "/", "format=avif").await;
    let page = get(&app, "/").await;
    assert_ne!(cold.tag(), page.tag());
    assert_eq!(photo_link(cold.text(), 1), photo_link(page.text(), 1));
    assert_eq!(get(&app, "/healthz").await.code, 200);
    let html = page.text();
    assert!(html.contains(r#"as="image" type="image/avif""#));
    assert!(html.contains(r#"width="420" height="16""#));
    let picture = html.split_once("id=\"tile-1\"").expect("tile").1;
    assert!(
        picture.find("<source type=\"image/avif\"").expect("AVIF")
            < picture.find("<source type=\"image/webp\"").expect("WebP")
    );
    let manifest = index(&cfg);
    let variants = manifest[path]["variants"].as_array().expect("ladder");
    assert_eq!(variants.len(), 2);
    for v in variants {
        let format = v["format"].as_str().expect("format");
        let hash = v["hash"].as_str().expect("hash");
        let id = first_photo_id(html);
        let url = format!("/images/{path}?w=400&format={format}&hash={hash}&photo={id}");
        assert!(html.contains(&format!("{} 400w", url.replace('&', "&amp;"))));
        let response = get(&app, &url).await;
        assert_eq!(response.headers["content-type"], format!("image/{format}"));
        assert_eq!(
            response.headers["cache-control"],
            "public, max-age=31536000, immutable"
        );
        assert_eq!(response.tag(), format!("\"{hash}\""));
        assert!(
            !response
                .body
                .windows(4)
                .any(|b| b.eq_ignore_ascii_case(b"exif"))
        );
        assert!(!response.body.windows(16).any(|b| b == b"PrivateGPSMarker"));
        let size = imagesize::blob_size(&response.body).expect("oriented output");
        assert_eq!((size.width, size.height), (400, 15));
    }
    let original = get(&app, "/images/featured/edge.png?original&w=400").await;
    assert_eq!(original.body.as_ref(), image);
    let file = cfg
        .cache_dir
        .join(variants[0]["file"].as_str().expect("file"));
    fs::remove_file(&file)?;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let repaired = get(&app, "/images/featured/edge.png?w=400").await;
            if repaired.headers["content-type"] == "image/webp" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("background repair");
    let repaired = get(&app, "/").await;
    assert_eq!(photo_link(cold.text(), 1), photo_link(repaired.text(), 1));
    watch.abort();
    Ok(())
}

#[tokio::test]
async fn downloads_leave_native_detail_and_avif_intact_across_restarts() -> std::io::Result<()> {
    check_download_cache(false).await
}

#[tokio::test]
async fn downloads_stay_separate_from_jxl_output_across_restarts() -> std::io::Result<()> {
    check_download_cache(true).await
}

const FULL_JXL: &str = "799--full.png?w=800&amp;format=jxl";

async fn wait_for_display_copies(app: &axum::Router, jxl: bool) {
    for format in ["webp", "avif"] {
        wait_for(
            app,
            "/",
            &format!("799--full.png?w=400&amp;format={format}"),
        )
        .await;
    }
    if jxl {
        wait_for(app, "/", "799--full.png?w=400&amp;format=jxl").await;
        wait_for(app, "/", FULL_JXL).await;
    }
}

async fn check_download_cache(jxl: bool) -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let source = dir.join("799--full.png");
    image::RgbaImage::new(799, 124)
        .save(&source)
        .expect("fixture");
    let original = fs::read(&source)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "featured")
        .set("DOWNLOADS", "true")
        .set("JXL_OUTPUT", if jxl { "true" } else { "false" });
    let (cfg, model) = startup_at(&env, root.path()).expect("startup");
    fs::create_dir_all(&cfg.config_dir)?;
    let settings = cfg.config_dir.join("downloads.json");
    fs::write(&settings, "[]")?;
    let year = time::OffsetDateTime::now_utc().year();
    let state = AppState::new(&cfg, model.clone(), year)?;
    let app = router_with(state.clone());
    let watch = tokio::spawn(state.clone().watch(cfg.clone())?);
    wait_for_display_copies(&app, jxl).await;
    let baseline = get(&app, "/").await;
    assert!(baseline.text().contains("?original&amp;"));
    fs::write(&settings, r#"[{"gallery":"featured","default":"web"}]"#)?;
    wait_for(&app, "/", "href=\"/download/web/").await;
    watch.abort();
    let _ = watch.await;
    let enabled = get(&app, "/").await;
    let link = enabled
        .text()
        .split_once(r#"class="download" href=""#)
        .expect("download")
        .1
        .split('"')
        .next()
        .expect("URL");
    let copy = get(&app, link).await;
    assert_eq!(copy.headers["content-type"], "image/webp");
    assert_ne!(copy.body, original);
    let manifest = index(&cfg);
    let files = manifest["featured/799--full.png"]["variants"]
        .as_array()
        .expect("copies");
    assert_eq!(files.len(), if jxl { 5 } else { 3 });
    let download = files
        .iter()
        .map(|v| v["file"].as_str().expect("file"))
        .find(|file| file.ends_with("-download.webp"))
        .expect("separate WebP");
    let download = cfg.cache_dir.join(download);
    assert_eq!(fs::read(&download)?, copy.body);
    let warm = router_with(AppState::new(&cfg, model.clone(), year)?);
    for site in [&app, &warm] {
        let page = get(site, "/").await;
        assert_eq!(page.tag(), enabled.tag());
        assert_eq!(get(site, link).await.body, copy.body);
        assert_eq!(
            page.text().matches("?original&amp;").count(),
            baseline.text().matches("?original&amp;").count()
        );
        assert!(page.text().contains("799--full.png?w=400&amp;format=avif"));
        assert_eq!(page.text().contains(FULL_JXL), jxl);
        assert!(!page.text().contains("799--full.png?w=800&amp;format=webp"));
        assert_eq!(
            get(site, "/images/featured/799--full.png?w=800&format=webp")
                .await
                .body,
            original
        );
    }
    fs::write(&settings, "[]")?;
    state.refresh(&cfg, model.clone(), year)?;
    let restarted = router_with(AppState::new(&cfg, model.clone(), year)?);
    for site in [&app, &restarted] {
        assert_eq!(get(site, link).await.code, 404);
        assert_eq!(get(site, "/").await.tag(), baseline.tag());
        assert_eq!(
            get(site, "/images/featured/799--full.png?w=800").await.body,
            original
        );
    }
    fs::remove_file(source)?;
    state.refresh(&cfg, model, year)?;
    for variant in files {
        let name = variant["file"].as_str().expect("file");
        assert!(!cfg.cache_dir.join(name).exists(), "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn between_rungs_keep_native_detail_in_preload_tiles_and_viewer() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    for width in [799, 1000] {
        image::RgbaImage::new(width, 124)
            .save(dir.join(format!("{width}--full.png")))
            .expect("fixture");
    }
    let (cfg, state) = site(root.path());
    let app = router_with(state.clone());
    let watch = tokio::spawn(state.watch(cfg)?);
    wait_for(&app, "/", "799--full.png?w=400&amp;format=webp").await;
    wait_for(&app, "/", "1000--full.png?w=800&amp;format=webp").await;
    for width in [799, 1000] {
        let page = get(&app, "/").await;
        let html = page.text();
        for section in ["class=\"gallery\"", "class=\"viewer\""] {
            let markup = html.split_once(section).expect("gallery or viewer").1;
            let candidate = markup
                .split("<source ")
                .find(|s| {
                    s.starts_with("type=")
                        && s.split_once('>')
                            .expect("source")
                            .0
                            .contains(&format!("{width}--full.png?"))
                })
                .expect("responsive source");
            let srcset = candidate
                .split_once("srcset=\"")
                .expect("candidates")
                .1
                .split_once('"')
                .expect("end")
                .0;
            assert!(
                srcset.ends_with(&format!(" {width}w")),
                "{section}: {srcset}"
            );
            assert!(srcset.contains("?original"));
            if width == 799 {
                assert!(html.contains(&format!("imagesrcset=\"{srcset}\"")));
            }
        }
    }
    watch.abort();
    Ok(())
}
