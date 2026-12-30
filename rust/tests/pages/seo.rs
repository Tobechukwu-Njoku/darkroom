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
    assert!(!local.text().contains(r#"property="og:"#));
    assert!(!local.text().contains(r#"name="twitter:"#));
    assert!(
        local
            .text()
            .contains(r#"class="permalink" href="/fauna#photo-"#)
    );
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
    check_photo_alt_text(home.text());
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
    let invalid = get(&app, "/fauna").await;
    assert!(!invalid.text().contains(r#"property="og:"#));
    Ok(())
}

fn check_photo_alt_text(html: &str) {
    // Count the tile and viewer separately from the social preview.
    assert_eq!(html.matches(r#" alt="Red fox in winter""#).count(), 2);
    assert_eq!(
        html.matches(r#" data-card-alt="Red fox in winter""#)
            .count(),
        1
    );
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
async fn covers_home_keeps_gallery_and_photo_addresses_across_refresh() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    for gallery in ["film", "urban"] {
        let folder = root.path().join("photos").join(gallery);
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("river.jpg"), JPEG)?;
    }
    fs::write(root.path().join("photos/film/cover.jpg"), JPEG)?;
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/appearance.json"),
        r#"{"useGalleryOrder":true,"galleries":[{"id":"film","cover":"river.jpg"}]}"#,
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "urban,film,film")
        .set("SHOW_PLACEHOLDERS", "false")
        .set("GALLERY_FILM_TITLE", "Light & shade")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("site");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let mut refresh = |setting| {
        env.set("HOME_PAGE", setting);
        let (cfg, content) = startup_at(&env, root.path()).expect("site");
        state.refresh(&cfg, content, 2026)
    };
    let original = get(&app, "/film").await;
    let (path, _) = share(original.text(), 1);
    for setting in ["gallery", "unknown"] {
        refresh(setting)?;
        assert_eq!(get(&app, "/").await.body, original.body);
    }
    refresh("covers")?;
    let home = get(&app, "/").await;
    home.check_scripts("/", false);
    assert_eq!(get(&app, "/index.html").await.body, home.body);
    let film = get(&app, "/film").await;
    assert_ne!(home.body, film.body);
    for (page, suffix) in [(&home, "/"), (&film, "/film")] {
        let url = format!("https://photos.example{suffix}");
        assert!(
            page.text()
                .contains(&format!(r#"rel="canonical" href="{url}""#))
        );
        assert!(
            page.text()
                .contains(&format!(r#"property="og:url" content="{url}""#))
        );
        assert!(
            page.text()
                .contains("https://photos.example/images/film/river.jpg?photo=")
        );
    }
    let covers = cover_grid(&home);
    assert_eq!(covers, cover_grid(&get(&app, "/sitemap").await));
    assert_eq!(covers.matches(r#"class="cover""#).count(), 2);
    assert!(covers.find("/film").expect("film") < covers.find("/urban").expect("urban"));
    assert!(covers.contains("Light &amp; shade"));
    assert!(!covers.contains("cover.jpg"));
    let xml = get(&app, "/sitemap.xml").await;
    assert!(
        xml.text()
            .contains("<url><loc>https://photos.example/</loc></url>")
    );
    assert_eq!(
        xml.text()
            .matches("<loc>https://photos.example/film</loc>")
            .count(),
        1
    );
    assert_eq!(xml.text().matches("<image:loc>").count(), 3);
    assert_eq!(share(film.text(), 1).0, path);
    check_shared_viewer(&app, path, &get(&app, path).await, &film).await;

    fs::remove_file(root.path().join("photos/urban/river.jpg"))?;
    refresh("covers")?;
    let single = get(&app, "/").await;
    assert_eq!(single.body, get(&app, "/film").await.body);
    assert!(
        single
            .text()
            .contains(r#"rel="canonical" href="https://photos.example/""#)
    );
    assert!(
        !get(&app, "/sitemap.xml")
            .await
            .text()
            .contains("/film</loc>")
    );
    Ok(())
}

fn cover_grid(page: &super::Reply) -> &str {
    page.text()
        .split_once(r#"<ul class="covers"#)
        .expect("covers")
        .1
        .split_once("</ul>")
        .expect("end")
        .0
}

#[tokio::test]
async fn empty_covers_have_names_and_no_image_requests() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("config"))?;
    fs::write(
        root.path().join("config/content.json"),
        r#"{"categories":[
            {"id":"coast","title":"  ","layout":"film","photos":[]},
            {"id":"forest","title":"Forest","layout":"film","photos":[]}
        ]}"#,
    )?;
    let mut env = Env::empty();
    env.set("HOME_PAGE", "covers");
    let (cfg, content) = startup_at(&env, root.path()).expect("site");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let home = get(&app, "/").await;
    let covers = cover_grid(&home);
    assert_eq!(covers.matches("No photos yet").count(), 2);
    assert!(!covers.contains("<img"));
    assert!(covers.contains("<span>coast</span>"));
    assert!(get(&app, "/coast").await.text().contains("No photos yet"));
    assert!(!home.text().contains("og:image"));
    assert!(
        get(&app, "/forest")
            .await
            .text()
            .contains(r#"rel="canonical" href="/forest""#)
    );
    Ok(())
}

#[tokio::test]
async fn only_rendered_local_photos_reach_the_image_map() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    fs::create_dir(root.path().join("config"))?;
    for name in [
        "café & <fox> #?%'s.jpg",
        "cover.jpg",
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
        .set("TYPOGRAPHY", "gallery")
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
        "cover.jpg",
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
    assert!(html.contains(&format!(r#"property="og:image" content="{image}""#)));
    check_curated_cards(&app, html, image).await;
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

async fn check_curated_cards(app: &axum::Router, html: &str, image: &str) {
    let preview = html.split_once("</head>").expect("head").0;
    assert!(
        preview
            .contains(r#"property="og:description" content="A &lt;quiet&gt; walk &amp; wildlife""#)
    );
    let (first, _) = share(html, 1);
    let (second, _) = share(html, 2);
    assert_ne!(first, second);
    for (path, description) in [
        (first, "Winter &quot;encounter&quot;"),
        (second, "Second view"),
    ] {
        let selected = get(app, path).await;
        let head = selected.text().split_once("</head>").expect("head").0;
        assert!(head.contains("--heading: 'Cormorant Garamond'"));
        assert_eq!(head.matches(r#"as="font""#).count(), 2);
        assert!(head.contains(r#"rel="preload" href="/assets/cormorant-garamond."#));
        assert!(head.contains(&format!(r#"property="og:image" content="{image}""#)));
        assert!(head.contains(&format!(
            r#"name="twitter:description" content="{description}""#
        )));
        let tags = head
            .split_once(r#"<link rel="canonical""#)
            .expect("canonical")
            .1
            .split_once(r#"<meta name="theme-color""#)
            .expect("theme")
            .0;
        for excluded in [
            "private",
            "crop",
            "stand-in",
            "unlisted",
            "hidden",
            "unfinished",
            "forged",
        ] {
            assert!(!tags.contains(excluded), "{excluded}");
        }
    }
}

fn share(html: &str, n: usize) -> (&str, &str) {
    let href = html
        .split(r#"class="permalink" href=""#)
        .nth(n)
        .expect("photo link")
        .split_once('"')
        .expect("attribute")
        .0;
    let (path, fragment) = href.split_once('#').expect("fragment");
    assert!(path.starts_with("/photo/"));
    assert!(path.ends_with(&format!(".{fragment}")));
    (path, fragment)
}

async fn check_shared_viewer(
    app: &axum::Router,
    path: &str,
    selected: &super::Reply,
    home: &super::Reply,
) {
    selected.check_scripts(path, true);
    assert_eq!(
        request(app, "HEAD", path, &[]).await.headers,
        selected.headers
    );
    let validate = [("if-none-match", selected.tag())];
    let cached = request(app, "GET", path, &validate).await;
    assert_eq!(cached.code, 304);
    for response in [selected, &cached] {
        assert_eq!(
            response.headers["content-security-policy"],
            home.headers["content-security-policy"]
        );
    }
}

#[tokio::test]
async fn curated_placeholder_named_cover_keeps_the_landscape_preview() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("river.jpg"), JPEG)?;
    image::RgbImage::new(100, 150)
        .save(dir.join("cover.jpg"))
        .expect("portrait");
    fs::create_dir(root.path().join("config"))?;
    fs::write(dir.join("unlisted.jpg"), JPEG)?;
    fs::write(
        root.path().join("config/appearance.json"),
        r#"{"useGalleryOrder":true,"galleries":[{"id":"urban"},{"id":"film","cover":"cover.jpg"}]}"#,
    )?;
    let model = json!({
        "autoScanFolders":false,
        "categories":[{"id":"film","layout":"film","title":"Film","photos":[
            {"src":"images/film/cover.jpg","w":150,"h":100,"placeholder":true},
            {"src":"images/film/river.jpg","w":150,"h":100}
        ]}]
    });
    fs::write(
        root.path().join("config/content.json"),
        serde_json::to_vec(&model)?,
    )?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example");
    let (cfg, content) = startup_at(&env, root.path()).expect("site");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let page = get(&app, "/").await;
    assert!(page.text().contains(r#"class="roll""#));
    assert!(!page.text().contains("unlisted.jpg"));
    assert_eq!(get(&app, "/urban").await.code, 404);
    assert!(page.text().contains("images/film/cover.jpg"));
    assert!(page.text().contains(
        r#"property="og:image" content="https://photos.example/images/film/river.jpg?photo="#
    ));
    let map = get(&app, "/sitemap").await;
    assert!(map.text().contains(r#"src="/images/film/river.jpg?"#));
    Ok(())
}

#[tokio::test]
async fn organiser_uses_only_published_galleries_and_photos() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let photos = root.path().join("photos");
    let city = photos.join("City Lights");
    for name in ["City Lights", "featured", "_private", "Zoo"] {
        let dir = photos.join(name);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("river.jpg"), JPEG)?;
    }
    fs::write(photos.join("_private/secret.jpg"), JPEG)?;
    fs::write(
        city.join("cover.jpg"),
        include_bytes!("../fixtures/square.jpeg"),
    )?;
    fs::write(
        city.join("my #1.png"),
        include_bytes!("../fixtures/tall.png"),
    )?;
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("GALLERIES", "auto");
    let mut settings = json!({"galleries":[
        {"id":"_private","cover":"secret.jpg","photoOrder":["secret.jpg"]},
        {"id":"City-Lights","cover":"my #1.png","layout":"film","photoOrder":["river.jpg"],
         "focalPoints":{"my #1.png":[25,70]}},
        {"id":"featured","cover":"secret.jpg","photoOrder":["secret.jpg"],
         "focalPoints":{"secret.jpg":[0,0]}}
    ]});
    let start = |settings: &serde_json::Value| -> std::io::Result<_> {
        fs::write(
            config.join("appearance.json"),
            serde_json::to_vec(settings)?,
        )?;
        let (cfg, content) = startup_at(&env, root.path()).expect("site");
        AppState::new(&cfg, content, 2026)
    };
    let default_order = router_with(start(&settings)?);
    assert_eq!(
        get(&default_order, "/").await.body,
        get(&default_order, "/featured").await.body
    );
    settings["useGalleryOrder"] = json!(true);
    let state = start(&settings)?;
    let app = router_with(state.clone());
    fs::create_dir(photos.join("Birds"))?;
    fs::write(photos.join("Birds/owl.jpg"), JPEG)?;
    for (filename, expected) in [
        ("my #1.png", "my%20%231.png"),
        ("cover.jpg", "cover.jpg"),
        ("river.jpg", "river.jpg"),
    ] {
        let (cfg, content) = startup_at(&env, root.path()).expect("refresh");
        state.refresh(&cfg, content, 2026)?;
        let home = get(&app, "/").await;
        assert_eq!(home.body, get(&app, "/City-Lights").await.body);
        assert!(home.text().contains(r#"class="roll""#));
        let first = home.text().split_once(r#"id="tile-1""#).expect("tile").1;
        let image = first.split_once("</picture>").expect("image").0;
        assert!(image.contains("/images/City%20Lights/river.jpg?"));
        let image = format!("/images/City%20Lights/{expected}");
        assert!(home.text().contains(&format!(
            r#"property="og:image" content="https://photos.example{image}?photo="#
        )));
        let map = get(&app, "/sitemap").await;
        assert!(map.text().contains(&format!(r#"src="{image}?"#)));
        assert_eq!(
            map.text().contains("--focus:25% 70%"),
            filename == "my #1.png"
        );
        assert!(!map.text().contains("--focus:0% 0%"));
        assert!(map.text().contains(r#"src="/images/featured/river.jpg?"#));
        assert!(!map.text().contains("secret.jpg"));
        assert_eq!(get(&app, "/_private").await.code, 404);
        let ids: Vec<_> = map
            .text()
            .split("class=\"cover\" href=\"/")
            .skip(1)
            .map(|link| link.split_once('"').expect("link").0)
            .collect();
        assert_eq!(ids, ["City-Lights", "featured", "Birds", "Zoo"]);
        fs::remove_file(city.join(filename))?;
    }
    Ok(())
}

#[tokio::test]
async fn named_cover_follows_published_gallery_order_and_refresh() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/City Lights");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("01-river.jpg"), JPEG)?;
    let square = include_bytes!("../fixtures/square.jpeg");
    fs::write(dir.join("cover.extra.jpg"), square)?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("GALLERIES", "auto");
    let (cfg, content) = startup_at(&env, root.path()).expect("site");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let initial = get(&app, "/").await;
    let river = share(initial.text(), 1);
    fs::write(dir.join("CoVeR.JpG"), square)?;
    fs::write(
        dir.join("cover.png"),
        include_bytes!("../fixtures/tall.png"),
    )?;
    for (expected, count) in [("CoVeR.JpG", 4), ("cover.png", 3), ("01-river.jpg", 2)] {
        let (cfg, content) = startup_at(&env, root.path()).expect("site");
        state.refresh(&cfg, content, 2026)?;
        let page = get(&app, "/").await;
        assert_eq!(share(page.text(), 1), river);
        assert_eq!(page.text().matches(r#"class="permalink""#).count(), count);
        let image = format!("/images/City%20Lights/{expected}");
        assert!(page.text().contains(&format!(
            r#"property="og:image" content="https://photos.example{image}?photo="#
        )));
        let map = get(&app, "/sitemap").await;
        assert!(map.text().contains(&format!(r#"src="{image}?"#)));
        fs::remove_file(dir.join(expected))?;
    }
    Ok(())
}

#[tokio::test]
async fn panorama_labels_keep_camera_positions_and_named_photos() -> std::io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("photos/urban");
    fs::create_dir_all(&dir)?;
    for (name, width) in [("01-IMG_1234", 470), ("02-pier", 600), ("03-bridge", 469)] {
        image::RgbImage::new(width, 200)
            .save(dir.join(format!("{name}.png")))
            .expect("png");
    }
    for setting in ["false", "true"] {
        let mut env = Env::empty();
        env.set("MOBILE_PANORAMA", setting)
            .set("GALLERIES", "urban")
            .set("GALLERY_URBAN_TITLE", "City & Sky");
        let (cfg, content) = startup_at(&env, tmp.path()).expect("gallery");
        let app = router_with(AppState::new(&cfg, content, 2026)?);
        let response = get(&app, "/urban").await;
        let html = response.text();
        let labels = if setting == "true" {
            [
                "View full panorama, Photo 1 of 3 in City &amp; Sky",
                "View full panorama 2, Pier",
            ]
        } else {
            ["View Photo 1 of 3 in City &amp; Sky", "View photo 2, Pier"]
        };
        for label in labels.into_iter().chain(["View photo 3, Bridge"]) {
            assert!(
                html.contains(&format!(r#"aria-label="{label}""#)),
                "{label}"
            );
        }
        assert!(html.contains(r#"role="group" aria-label="Photo 1 of 3 in City &amp; Sky""#));
    }
    Ok(())
}

#[tokio::test]
async fn studio_order_updates_positions_and_keeps_links_and_cover() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/urban");
    fs::create_dir_all(&dir)?;
    for name in ["pier.jpg", "IMG_1234.jpg", "bridge.jpg"] {
        fs::write(dir.join(name), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("GALLERIES", "urban");
    let (cfg, mut content) = startup_at(&env, root.path()).expect("site");
    let gallery = &mut content.model["categories"][0];
    gallery["photos"] = json!([
        {"src":"images/urban/pier.jpg","w":1,"h":1,"alt":"Old pier","caption":"At dusk"},
        {"src":"images/urban/bridge.jpg","w":1,"h":1},
    ]);
    let original = router_with(AppState::new(&cfg, content.clone(), 2026)?);
    let before = get(&original, "/urban").await;
    let (_, id) = share(before.text(), 3);
    let link = format!("/contact?photo=urban.{id}");
    let enquiry = get(&original, &link).await;
    assert!(enquiry.text().contains("Urban · Photo 3"));
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    fs::write(
        config.join("appearance.json"),
        r#"{"galleries":[{"id":"urban","photoOrder":["IMG_1234.jpg","pier.jpg"]}]}"#,
    )?;
    let (cfg, _) = startup_at(&env, root.path()).expect("ordered site");
    let app = router_with(AppState::new(&cfg, content, 2026)?);
    let ordered = get(&app, "/urban").await;
    let html = ordered.text();
    for (old, new) in [(3, 1), (1, 2), (2, 3)] {
        assert_eq!(share(before.text(), old), share(html, new));
    }
    assert!(html.contains(r#"aria-label="View Photo 1 of 3 in Urban""#));
    assert!(html.contains(r#"aria-label="View photo 2, Old pier""#));
    assert!(html.contains("<figcaption>At dusk</figcaption>"));
    assert!(
        html.contains(
            r#"property="og:image" content="https://photos.example/images/urban/pier.jpg?"#
        )
    );
    let (path, _) = share(html, 1);
    let card = get(&app, path).await;
    assert!(
        card.text()
            .contains(r#"property="og:image:alt" content="Photo 1 of 3 in Urban""#)
    );
    let enquiry = get(&app, &link).await;
    assert!(enquiry.text().contains("Urban · Photo 1"));
    assert!(
        enquiry
            .text()
            .contains(r#"src="/images/urban/IMG_1234.jpg?"#)
    );
    Ok(())
}

#[tokio::test]
async fn camera_labels_follow_published_order_and_keep_share_links() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/urban");
    fs::create_dir_all(&dir)?;
    for file in ["DSC00477.jpg", "IMG_1234.jpg", "_DSC7168-2.jpg"] {
        fs::write(dir.join(file), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("GALLERIES", "urban");
    let (cfg, mut content) = startup_at(&env, root.path()).expect("site");
    let gallery = &mut content.model["categories"][0];
    gallery["title"] = json!("Stone & Sky");
    gallery["photos"] = json!([
        {"src":"images/urban/missing.jpg","w":1,"h":1},
        {"src":"images/urban/IMG_1234.jpg","w":1,"h":1,"alt":"Arch & river","contextualAlt":true},
        {"src":"images/urban/_DSC7168-2.jpg","w":1,"h":1}
    ]);
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let home = get(&app, "/").await;
    let html = home.text();
    for fragment in [
        r#"aria-label="View photo 1, Arch &amp; river""#,
        r#"aria-label="View Photo 2 of 3 in Stone &amp; Sky""#,
        r#"alt="Photo 2 of 3 in Stone &amp; Sky""#,
        r#"role="group" aria-label="Photo 1 of 3""#,
        r#"alt="Photo 3 of 3 in Stone &amp; Sky""#,
    ] {
        assert!(html.contains(fragment), "{fragment}");
    }
    for n in [2, 3] {
        let (_, id) = share(html, n);
        let shot = html
            .split_once(&format!(r#"class="shot" id="{id}" "#))
            .expect("viewer target")
            .1;
        assert!(shot.starts_with(&format!(
            r#"tabindex="-1" role="group" aria-label="Photo {n} of 3 in Stone &amp; Sky""#
        )));
        let (image, _) = shot.split_once("</picture>").expect("viewer picture");
        assert!(image.contains(&format!(r#"alt="Photo {n} of 3" aria-hidden="true""#)));
    }
    let (path, fragment) = share(html, 2);
    let shared = get(&app, path).await;
    assert!(
        shared
            .text()
            .contains(r#"property="og:image:alt" content="Photo 2 of 3 in Stone &amp; Sky""#)
    );
    assert!(
        shared
            .text()
            .contains(r#"property="og:title" content="Stone &amp; Sky""#)
    );
    let enquiry = get(&app, &format!("/contact?photo=urban.{fragment}")).await;
    assert!(enquiry.text().contains("Stone &amp; Sky · Photo 2"));
    assert!(!enquiry.text().contains("Photo 2 of 3"));

    fs::remove_file(dir.join("IMG_1234.jpg"))?;
    state.refresh(&cfg, content, 2026)?;
    let updated = get(&app, path).await;
    assert!(
        updated
            .text()
            .contains(r#"property="og:image:alt" content="Photo 1 of 2 in Stone &amp; Sky""#)
    );
    Ok(())
}

#[tokio::test]
async fn social_cards_follow_published_photos_independently_of_the_cover() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/urban");
    fs::create_dir_all(&dir)?;
    let portrait = dir.join("01-portrait.jpg");
    fs::write(&portrait, include_bytes!("../fixtures/square.jpeg"))?;
    fs::write(dir.join("02-river.jpg"), JPEG)?;
    let mut env = Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("SITE_NAME", "Pat & Sam")
        .set("GALLERY_URBAN_TITLE", "City <lights>")
        .set("GALLERIES", "urban,film");
    let (cfg, content) = startup_at(&env, root.path()).expect("site");
    let state = AppState::new(&cfg, content, 2026)?;
    let app = router_with(state.clone());
    let home = request(&app, "GET", "/", SPOOFED).await;
    let head = home.text().split_once("</head>").expect("head").0;
    assert!(head.contains(r#"property="og:url" content="https://photos.example/""#));
    assert!(head.contains(
        r#"property="og:image" content="https://photos.example/images/urban/02-river.jpg?photo="#
    ));
    assert!(head.contains(r#"property="og:title" content="City &lt;lights&gt; · Pat &amp; Sam""#));
    assert!(!get(&app, "/film").await.text().contains("og:image"));
    let (path, fragment) = share(home.text(), 1);
    let (other, _) = share(home.text(), 2);
    let selected = request(&app, "GET", path, SPOOFED).await;
    check_shared_viewer(&app, path, &selected, &home).await;
    let head = selected.text().split_once("</head>").expect("head").0;
    for tag in [
        format!(r#"property="og:url" content="https://photos.example{path}""#),
        format!(r#"rel="canonical" href="https://photos.example{path}""#),
        r#"property="og:image" content="https://photos.example/images/urban/01-portrait.jpg?photo="#.into(),
        r#"name="twitter:image" content="https://photos.example/images/urban/01-portrait.jpg?photo="#.into(),
        r#"name="twitter:card" content="summary_large_image""#.into(),
        r#"name="twitter:description" content="Portrait""#.into(),
    ] {
        assert!(head.contains(&tag), "{tag}");
    }
    assert_eq!(head.matches("og:image\"").count(), 1);
    assert!(!head.contains("wrong.example"));
    assert!(
        selected
            .text()
            .contains(&format!(r#"class="shot" autofocus id="{fragment}""#))
    );
    assert!(
        selected
            .text()
            .contains(&format!(r#"href="/contact?photo=urban.{fragment}""#))
    );
    assert_eq!(
        selected.headers["content-length"],
        selected.body.len().to_string()
    );
    assert_eq!(selected.headers["cache-control"], "no-cache");
    let validate = [("if-none-match", selected.tag())];
    let encoded = request(&app, "GET", path, &[("accept-encoding", "br, gzip")]).await;
    assert_eq!(encoded.decoded(), selected.body);
    assert_eq!(encoded.headers["vary"], "Accept-Encoding");
    assert_eq!(
        request(&app, "GET", path, &[("accept-encoding", "identity;q=0")])
            .await
            .code,
        406
    );
    for url in ["/urban", other] {
        assert_eq!(request(&app, "GET", url, &validate).await.code, 200);
    }
    assert_eq!(
        request(&app, "GET", path, &[("if-match", home.tag())])
            .await
            .code,
        412
    );
    assert_eq!(request(&app, "POST", path, &[]).await.code, 405);
    assert_eq!(get(&app, &path.replace("urban.", "film.")).await.code, 404);
    let renamed = dir.join("03-portrait.jpg");
    fs::rename(portrait, &renamed)?;
    assert_eq!(request(&app, "GET", path, &validate).await.code, 404);
    let refresh = || {
        let (cfg, content) = startup_at(&env, root.path()).expect("refresh");
        state.refresh(&cfg, content, 2026)
    };
    refresh()?;
    let reordered = request(&app, "GET", path, &validate).await;
    assert_eq!(reordered.code, 200);
    assert_eq!(share(reordered.text(), 2), (path, fragment));
    assert!(reordered.text().contains(
        r#"property="og:image" content="https://photos.example/images/urban/03-portrait.jpg?photo="#
    ));
    fs::write(renamed, JPEG)?;
    refresh()?;
    assert_eq!(get(&app, path).await.code, 404);
    Ok(())
}
