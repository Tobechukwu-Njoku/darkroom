use super::{get, request};
use darkroom::{AppState, jsenv::Env, router_with, startup_at};
use serde_json::json;
use std::fs;

const JPEG: &[u8] = include_bytes!("../fixtures/wide.jpeg");
const SPOOFED: &[(&str, &str)] = &[
    ("host", "wrong.example"),
    ("x-forwarded-host", "wrong.example"),
    ("x-forwarded-proto", "http"),
    ("forwarded", "host=wrong.example;proto=http"),
];

#[tokio::test]
async fn origin_changes_rebuild_the_snapshot_and_ignore_headers() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let folder = root.path().join("photos/fauna");
    fs::create_dir_all(&folder)?;
    let file = folder.join("01-red-fox-in-winter.jpg");
    fs::write(&file, JPEG)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "fauna,film,fauna")
        .set("TRUST_PROXY", "true")
        .set("SITE_NAME", "Pat & Sam")
        .set("GALLERY_FAUNA_TAGLINE", "Winter light");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let local = request(&app, "GET", "/fauna?draft", SPOOFED).await;
    assert!(local.text().contains(r#"rel="canonical" href="/""#));
    assert!(
        local
            .text()
            .contains(r#"itemprop="contentUrl" href="/images/fauna/"#)
    );
    assert!(!local.text().contains("wrong.example"));
    for path in ["/sitemap.xml", "/robots.txt"] {
        assert_eq!(request(&app, "GET", path, SPOOFED).await.code, 404);
    }
    env.set("PUBLIC_URL", "https://photos.example:8443/");
    let refresh = |env: &Env| {
        let (cfg, content) = startup_at(env, root.path()).expect("config");
        state.refresh(&cfg, content, 2026)
    };
    refresh(&env)?;
    let home = request(&app, "GET", "/index.html?from=test", SPOOFED).await;
    assert_ne!(local.tag(), home.tag());
    assert_eq!(home.body, get(&app, "/").await.body);
    assert_eq!(home.body, get(&app, "/fauna").await.body);
    for fragment in [
        r#"rel="canonical" href="https://photos.example:8443/""#,
        r#"name="description" content="Fauna photography by Pat &amp; Sam. Winter light""#,
        r#"itemtype="https://schema.org/ImageGallery""#,
        r#"itemtype="https://schema.org/ImageObject""#,
        r#"itemprop="creator" itemscope itemtype="https://schema.org/Person""#,
        r#"itemprop="name" content="Pat &amp; Sam""#,
        r#"itemprop="description" content="Red fox in winter""#,
    ] {
        assert!(home.text().contains(fragment), "{fragment}");
    }
    assert_eq!(home.text().matches(r#"alt="Red fox in winter""#).count(), 2);
    assert!(!home.text().contains("wrong.example"));
    for path in ["/film", "/about", "/sitemap"] {
        let page = get(&app, path).await;
        assert!(page.text().contains(&format!(
            r#"rel="canonical" href="https://photos.example:8443{path}""#
        )));
    }
    for path in ["/contact", "/thanks"] {
        let page = get(&app, path).await;
        assert!(page.text().contains(r#"name="robots" content="noindex""#));
        assert!(!page.text().contains("canonical"));
    }
    let robots = request(&app, "GET", "/robots.txt", SPOOFED).await;
    assert_eq!(
        robots.text(),
        "Sitemap: https://photos.example:8443/sitemap.xml\n"
    );
    let xml = request(&app, "GET", "/sitemap.xml", SPOOFED).await;
    assert_eq!(
        xml.headers["content-type"],
        "application/xml; charset=utf-8"
    );
    assert_eq!(xml.text().matches("<url>").count(), 4);
    assert_eq!(xml.text().matches("<image:loc>").count(), 1);
    assert!(
        xml.text()
            .contains("<loc>https://photos.example:8443/</loc>")
    );
    assert!(!xml.text().contains("wrong.example"));
    assert_eq!(
        get(&app, "/sitemap").await.headers["content-type"],
        "text/html; charset=utf-8"
    );
    check_crawler_routes(&app).await;
    fs::remove_file(file)?;
    refresh(&env)?;
    let changed = request(&app, "GET", "/sitemap.xml", &[("if-none-match", xml.tag())]).await;
    assert_eq!(changed.code, 200);
    assert!(!changed.text().contains("<image:loc>"));
    assert_eq!(robots.tag(), get(&app, "/robots.txt").await.tag());
    refresh(env.set("PUBLIC_URL", "https://example.org/unsupported"))?;
    assert_eq!(get(&app, "/sitemap.xml").await.code, 404);
    assert_eq!(get(&app, "/robots.txt").await.code, 404);
    Ok(())
}

async fn check_crawler_routes(app: &axum::Router) {
    for route in ["/sitemap.xml", "/robots.txt"] {
        let response = get(app, route).await;
        assert_eq!(response.headers["cache-control"], "no-cache");
        let accept = ("accept-encoding", "br");
        let br = request(app, "GET", route, &[accept]).await;
        assert_eq!(br.decoded(), response.body);
        assert_ne!(br.tag(), response.tag());
        let head = request(app, "HEAD", route, &[accept]).await;
        assert_eq!(head.headers, br.headers);
        assert!(head.body.is_empty());
        assert_eq!(
            request(app, "GET", route, &[accept, ("if-none-match", br.tag())])
                .await
                .code,
            304
        );
        assert_eq!(request(app, "POST", route, &[]).await.code, 405);
    }
}

#[tokio::test]
async fn only_rendered_local_photos_reach_the_image_map() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    fs::create_dir(root.path().join("config"))?;
    for name in [
        "café & <fox> #?%'s.jpg",
        "unlisted.jpg",
        ".hidden.jpg",
        "stand-in.jpg",
    ] {
        fs::write(dir.join(name), JPEG)?;
    }
    fs::write(dir.join("unfinished.jpg"), &JPEG[..20])?;
    let file = "images/film/caf%C3%A9%20%26%20%3Cfox%3E%20%23%3F%25's.jpg";
    let photo = json!({
        "src": format!("{file}?private=omit#crop"), "w":1, "h":1,
        "alt":"A fox & cub", "caption":"At <dawn>", "description":"Winter \"encounter\""
    });
    let model = json!({
        "autoScanFolders":false,
        "categories":[{"id":"film", "layout":"film", "title":"Film",
            "description":"A <quiet> walk & wildlife", "photos":[
                photo, {"src":file,"w":1,"h":1,"caption":"Second view"},
                {"src":"images/film/stand-in.jpg","w":1,"h":1,"placeholder":true},
                {"src":"images/film/unfinished.jpg","w":1,"h":1},
                {"src":"images/film/.hidden.jpg","w":1,"h":1},
                {"src":"assets/not-real.jpg","w":1,"h":1,"photoId":"forged"}
            ]}]
    });
    fs::write(
        root.path().join("config/content.json"),
        serde_json::to_vec(&model)?,
    )?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://portfolio.example")
        .set("ABOUT_BIO", "Film & wildlife");
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let xml = get(&app, "/sitemap.xml").await;
    let page = get(&app, "/").await;
    let image = xml
        .text()
        .split_once("<image:loc>")
        .expect("image")
        .1
        .split_once("</image:loc>")
        .expect("closing tag")
        .0;
    assert!(image.starts_with(&format!("https://portfolio.example/{file}?photo=")));
    assert_eq!(
        get(
            &app,
            image
                .strip_prefix("https://portfolio.example")
                .expect("origin")
        )
        .await
        .body
        .as_ref(),
        JPEG
    );
    assert_eq!(xml.text().matches("<image:loc>").count(), 1);
    for excluded in [
        "unlisted",
        "hidden",
        "stand-in",
        "unfinished",
        "not-real",
        "private",
        "crop",
        "contact",
        "thanks",
        "healthz",
        "index.html",
    ] {
        assert!(!xml.text().contains(excluded), "{excluded}");
    }
    let html = page.text();
    assert_eq!(html.matches("https://schema.org/ImageObject").count(), 2);
    assert!(html.contains(&format!(r#"itemprop="contentUrl" href="{image}""#)));
    assert!(html.contains(r#"name="description" content="A &lt;quiet&gt; walk &amp; wildlife""#));
    assert!(html.contains(r#"alt="A fox &amp; cub""#));
    assert!(html.contains(r#"alt="Second view""#));
    assert!(html.contains(r#"itemprop="description" content="Winter &quot;encounter&quot;""#));
    assert!(html.contains(r#"itemprop="caption" content="At &lt;dawn&gt;""#));
    assert!(
        get(&app, "/about")
            .await
            .text()
            .contains(r#"name="description" content="Film &amp; wildlife""#)
    );
    Ok(())
}
