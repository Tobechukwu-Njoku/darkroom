use darkroom::{AppState, jsenv::Env, router_with, startup_at};
use serde_json::json;
use std::{fs, path::Path, process::Command};
use tower::ServiceExt;

fn fixtures(root: &Path) -> std::io::Result<()> {
    let mut categories = Vec::new();
    for id in ["urban", "film"] {
        let dir = root.join("photos").join(id);
        fs::create_dir_all(&dir)?;
        let mut photos = Vec::new();
        for width in [470, 600, 469] {
            let image = image::RgbImage::from_fn(width, 200, |x, _| {
                image::Rgb(if x < 40 || x >= width - 40 {
                    [255, 0, 0]
                } else {
                    [0, 100, 150]
                })
            });
            image.save(dir.join(format!("{width}.png"))).expect("png");
            photos.push(json!({
                "src":format!("images/{id}/{width}.png"), "caption":format!("Frame {width}"),
                "alt":"Colour bands", "w":width, "h":200, "cropStyle":"--focus:1% 2%"
            }));
        }
        categories.push(json!({"id":id, "title":id, "layout":id, "photos":photos}));
    }
    fs::create_dir_all(root.join("config"))?;
    fs::write(
        root.join("config/appearance.json"),
        r#"{"galleries":[
            {"id":"urban","cover":"470.png","focalPoints":{"470.png":[90,20],"469.png":[0,100]}},
            {"id":"film","cover":"470.png"}
        ]}"#,
    )?;
    fs::write(
        root.join("config/content.json"),
        serde_json::to_vec(&json!({"autoScanFolders":false, "categories":categories}))?,
    )
}

fn gallery(root: &Path, setting: &str) -> std::io::Result<AppState> {
    let mut env = Env::empty();
    env.set("MOBILE_PANORAMA", setting)
        .set("HOME_PAGE", "covers");
    let (cfg, content) = startup_at(&env, root).expect("gallery");
    AppState::new(&cfg, content, 2026)
}

#[tokio::test]
async fn only_opted_in_wide_tiles_change() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    fixtures(tmp.path())?;
    let mut viewers = Vec::new();
    for setting in ["false", "TRUE", "true"] {
        let app = router_with(gallery(tmp.path(), setting)?);
        let response = app
            .oneshot(
                axum::http::Request::get("/urban")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let html = String::from_utf8(bytes.to_vec()).expect("html");
        let (tiles, viewer) = html.split_once("class=\"viewer\"").expect("viewer");
        assert_eq!(tiles.matches("<figcaption>").count(), 3);
        assert_eq!(
            tiles.matches("--focus:90% 20%").count(),
            usize::from(setting == "true")
        );
        assert!(!tiles.contains("--focus:0% 100%"));
        assert!(!html.contains("--focus:1% 2%"));
        assert!(!viewer.contains("--focus:"));
        assert_eq!(
            tiles.matches("class=\"ph panorama\"").count(),
            if setting == "true" { 2 } else { 0 }
        );
        viewers.push(viewer.to_owned());
    }
    assert!(viewers.windows(2).all(|pair| pair[0] == pair[1]));
    Ok(())
}

#[tokio::test]
#[ignore = "requires Node, Playwright and its browsers"]
async fn panorama_browsers() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    fixtures(tmp.path())?;
    let app = router_with(gallery(tmp.path(), "true")?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let status = tokio::task::spawn_blocking(move || {
        Command::new("node")
            .args(["tests/panorama.cjs", &url])
            .status()
    })
    .await?;
    server.abort();
    assert!(status?.success());
    Ok(())
}
