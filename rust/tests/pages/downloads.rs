use super::{get, request};
use darkroom::{AppState, jsenv::Env, router_with, startup_at};
use std::{fs, io, path::Path};

const JPEG: &[u8] = include_bytes!("../fixtures/wide.jpeg");
const RULES: &str =
    r#"[{"gallery":"film","default":"original","photos":[{"file":"b.jpg","mode":"off"}]}]"#;

fn setup(root: &Path) -> io::Result<Env> {
    fs::create_dir(root.join("config"))?;
    fs::write(root.join("config/downloads.json"), RULES)?;
    for name in ["film", "urban"] {
        let dir = root.join("photos").join(name);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("a #\".jpg"), JPEG)?;
        fs::write(dir.join("b.jpg"), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("GALLERIES", "film,urban")
        .set("MULTILINGUAL", "true")
        .set("DOWNLOADS", "true");
    Ok(env)
}

fn links(html: &str) -> Vec<&str> {
    html.split(r#"class="download" href=""#)
        .skip(1)
        .map(|rest| rest.split_once('"').expect("href").0)
        .collect()
}

async fn web_gallery(root: &Path) -> io::Result<(axum::Router, tokio::task::JoinHandle<()>)> {
    let mut env = setup(root)?;
    env.set("TYPOGRAPHY", "analog");
    fs::write(
        root.join("config/downloads.json"),
        r#"[{"gallery":"film","photos":[{"file":"b.jpg","mode":"web"}]}]"#,
    )?;
    let (cfg, model) = startup_at(&env, root).expect("config");
    let state = AppState::new(&cfg, model, 2026)?;
    let app = router_with(state.clone());
    let watch = tokio::spawn(state.watch(cfg)?);
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while links(get(&app, "/film").await.text()).is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("background web copy");
    Ok((app, watch))
}

#[tokio::test]
async fn downloads_generate_a_small_web_copy_only_for_the_selected_photo() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (app, watch) = web_gallery(root.path()).await?;
    let page = get(&app, "/film").await;
    let urls = links(page.text());
    assert_eq!(urls.len(), 1);
    let copy = get(&app, urls[0]).await;
    assert_eq!(copy.headers["content-type"], "image/webp");
    assert!(
        copy.headers["content-disposition"]
            .to_str()
            .expect("filename")
            .ends_with(".webp\"")
    );
    assert_ne!(copy.body, JPEG);
    assert_eq!(get(&app, "/images/film/b.jpg").await.body, JPEG);
    assert_eq!(get(&app, "/images/film/b.jpg?original").await.body, JPEG);
    let photo = page
        .text()
        .split(r#"class="shot" id=""#)
        .nth(2)
        .expect("second")
        .split('"')
        .next()
        .expect("id");
    assert_eq!(urls[0], format!("/download/web/film.{photo}"));
    watch.abort();
    Ok(())
}

#[tokio::test]
#[ignore = "requires Node, Playwright and its browsers"]
async fn downloads_browsers() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (app, watch) = web_gallery(root.path()).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let status = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .args(["tests/downloads.cjs", &url])
            .status()
    })
    .await?;
    server.abort();
    watch.abort();
    assert!(status?.success());
    Ok(())
}

#[tokio::test]
async fn downloads_require_current_publication_and_selection() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let env = setup(root.path())?;
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, model.clone(), 2026)?;
    let app = router_with(state.clone());
    let page = get(&app, "/film").await;
    page.check_scripts("/film", true);
    let urls = links(page.text());
    assert_eq!(urls.len(), 1);
    let url = urls[0];
    assert!(url.starts_with("/download/original/film.photo-"));
    assert!(
        page.text()
            .contains("download lang=\"en\" aria-label=\"Download original\"")
    );
    for (code, label) in [
        ("fr", "Télécharger l’original"),
        ("de", "Original herunterladen"),
        ("it", "Scarica l’originale"),
        ("es", "Descargar el original"),
    ] {
        let page = get(&app, &format!("/film?lang={code}")).await;
        assert_eq!(links(page.text()), urls);
        assert!(
            page.text()
                .contains(&format!("lang=\"{code}\" aria-label=\"{label}\""))
        );
    }
    let urban = get(&app, "/urban").await;
    assert_eq!(links(urban.text()), [] as [&str; 0]);
    for (gallery, html) in [("film", page.text()), ("urban", urban.text())] {
        let id = html
            .split(r#"class="shot" id=""#)
            .nth(2)
            .expect("second")
            .split('"')
            .next()
            .expect("id");
        assert_eq!(
            get(&app, &format!("/download/original/{gallery}.{id}"))
                .await
                .code,
            404
        );
    }
    let download = get(&app, url).await;
    assert_eq!(download.code, 200);
    assert_eq!(download.body, JPEG);
    let id = url.split_once("photo-").expect("photo").1;
    let disposition = format!("attachment; filename=\"photo-{id}.jpg\"");
    let head = request(&app, "HEAD", url, &[]).await;
    for reply in [&download, &head] {
        assert_eq!(reply.headers["content-disposition"], disposition);
        assert_eq!(reply.headers["content-type"], "image/jpeg");
        assert_eq!(reply.headers["content-length"], JPEG.len().to_string());
        assert_eq!(reply.headers["cache-control"], "no-store");
        assert_eq!(reply.tag(), download.tag());
    }
    assert!(head.body.is_empty());
    let conditional = [("if-none-match", download.tag())];
    assert_eq!(request(&app, "GET", url, &conditional).await.code, 304);
    let failed = request(&app, "GET", url, &[("if-match", "\"stale\"")]).await;
    assert_eq!(failed.code, 412);
    assert!(!failed.headers.contains_key("content-disposition"));
    assert_eq!(request(&app, "POST", url, &[]).await.code, 405);
    assert_eq!(get(&app, &url.replace("original", "web")).await.code, 404);

    let settings = cfg.config_dir.join("downloads.json");
    fs::remove_file(&settings)?;
    assert_eq!(request(&app, "GET", url, &conditional).await.code, 404);
    fs::write(&settings, "[]")?;
    state.refresh(&cfg, model.clone(), 2026)?;
    assert_eq!(links(get(&app, "/film").await.text()), [] as [&str; 0]);
    assert_eq!(get(&app, url).await.code, 404);
    fs::write(&settings, RULES)?;
    state.refresh(&cfg, model.clone(), 2026)?;
    assert_eq!(get(&app, url).await.code, 200);
    let source = cfg.photos_dir.join("film/a #\".jpg");
    fs::remove_file(&source)?;
    assert_eq!(get(&app, url).await.code, 404);
    // Ensure a new identity even on filesystems that immediately reuse inodes.
    fs::write(&source, include_bytes!("../fixtures/square.jpeg"))?;
    assert_eq!(request(&app, "GET", url, &conditional).await.code, 404);
    state.refresh(&cfg, model, 2026)?;
    assert_eq!(get(&app, url).await.code, 404);
    let replacement = get(&app, "/film").await;
    assert_ne!(links(replacement.text())[0], url);
    Ok(())
}

#[tokio::test]
async fn downloads_default_off_and_reject_ambiguous_or_invalid_settings() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut env = setup(root.path())?;
    env.set("MULTILINGUAL", "false");
    let render = |env: &Env| {
        let (cfg, model) = startup_at(env, root.path()).expect("config");
        Ok::<_, io::Error>(router_with(AppState::new(&cfg, model, 2026)?))
    };
    let enabled = get(&render(&env)?, "/film").await;
    let url = links(enabled.text())[0];
    env.set("DOWNLOADS", "TRUE");
    let app = render(&env)?;
    assert_eq!(get(&app, url).await.code, 404);
    assert_eq!(links(get(&app, "/film").await.text()), [] as [&str; 0]);
    assert_eq!(get(&app, "/images/film/b.jpg?original").await.body, JPEG);
    env.set("DOWNLOADS", "true");
    let settings = root.path().join("config/downloads.json");
    for invalid in [
        r#"[["film","original",[]]]"#,
        r#"[{"gallery":"film","default":"original","photos":[["b.jpg","off"]]}]"#,
        r#"[{"gallery":"film","default":{"original":null}}]"#,
        r#"[{"gallery":"film","default":"original","photos":[{"file":"b.jpg","mode":{"off":null}}]}]"#,
        r#"[{"gallery":"film","default":"off","default":"original"}]"#,
        r#"[{"gallery":"film","default":"original","photos":[{"file":"b.jpg","mode":"web","mode":"off"}]}]"#,
        r#"[{"gallery":"film","default":"original","files":[]}]"#,
        r#"[{"gallery":"film","default":"original"},{"gallery":"film"}]"#,
        r#"[{"gallery":"film","default":"original","photos":[{"file":"../a.jpg","mode":"off"}]}]"#,
        r#"[{"gallery":"film","default":"original","photos":[{"file":"b.jpg","mode":"off"},{"file":"b.jpg","mode":"web"}]}]"#,
        r#"[{"gallery":"film","default":"original"},{"gallery":"contact"}]"#,
        r#"[{"gallery":"film","default":"original"},{"gallery":"urban","default":"all"}]"#,
    ] {
        fs::write(&settings, invalid)?;
        assert_eq!(get(&render(&env)?, url).await.code, 404, "{invalid}");
    }
    fs::write(&settings, format!("{RULES}{}", " ".repeat(65536)))?;
    assert_eq!(get(&render(&env)?, url).await.code, 404);
    fs::write(
        &settings,
        r#"[{"gallery":"film","photos":[{"file":"b.jpg","mode":"original"}]}]"#,
    )?;
    fs::write(
        root.path().join("config/content.json"),
        r#"{"categories":[{"id":"film","title":"Film","layout":"film","photos":[
        {"src":"images/film/b.jpg","w":1,"h":1},
        {"src":"images/urban/b.jpg","w":1,"h":1},
        {"src":"images/film/a%20%23%22.jpg","w":1,"h":1,"download":"original"}
    ]}]}"#,
    )?;
    let page = get(&render(&env)?, "/film").await;
    assert_eq!(page.text().matches(r#"class="shot" id=""#).count(), 3);
    assert_eq!(links(page.text()), [] as [&str; 0]);
    Ok(())
}
