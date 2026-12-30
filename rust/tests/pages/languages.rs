use super::{get, request};
use darkroom::{AppState, jsenv::Env, router_with, startup_at};
use serde_json::json;
use std::fs;

const JPEG: &[u8] = include_bytes!("../fixtures/wide.jpeg");

fn shot_ids(html: &str) -> Vec<&str> {
    html.split(r#"class="shot" id=""#)
        .skip(1)
        .map(|s| s.split_once('"').expect("id").0)
        .collect()
}

#[test]
fn multilingual_validation_keeps_private_settings_out_of_output() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    let mut env = Env::empty();
    for translations in [
        json!({"fr":{"galleries":{"film":{"photos":{"PRIVATE.jpg":{"alt":false}}}}}}),
        json!({"it":{"galleries":{"film":{"photos":{"../PRIVATE.jpg":{"alt":"Sea"}}}}}}),
        json!({"de":{"about":{"bio":[]}}}),
        json!({"en":{"slogan":"PRIVATE"}}),
    ] {
        fs::write(
            config.join("content.json"),
            json!({"translations":translations}).to_string(),
        )?;
        env.set("MULTILINGUAL", "false");
        let (_, content) = startup_at(&env, root.path()).expect("disabled");
        assert!(!content.to_content_js().contains("translations"));
        env.set("MULTILINGUAL", "true");
        let error = startup_at(&env, root.path())
            .expect_err("invalid text")
            .to_string();
        assert!(error.contains("translations") && !error.contains("PRIVATE"));
    }
    Ok(())
}

#[tokio::test]
async fn multilingual_authored_text_follows_the_public_photo() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config");
    let film = root.path().join("photos/film");
    fs::create_dir_all(&film)?;
    fs::create_dir(&config)?;
    fs::write(film.join("description.txt"), "On the pier")?;
    fs::write(film.join("a.jpg"), JPEG)?;
    fs::write(film.join("b.jpg"), JPEG)?;
    fs::write(
        config.join("content.json"),
        include_bytes!("../fixtures/translations.json"),
    )?;
    fs::write(
        config.join("appearance.json"),
        r#"{"galleries":[{"id":"film","photoOrder":["b.jpg"]}]}"#,
    )?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film,urban")
        .set("HOME_PAGE", "covers")
        .set("SHOW_GALLERY_INTROS", "true")
        .set("MULTILINGUAL", "true")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, model) = startup_at(&env, root.path()).expect("site");
    let state = AppState::new(&cfg, model, 2026)?;
    let app = router_with(state.clone());
    let base = get(&app, "/film").await;
    let ids = shot_ids(base.text());
    assert_eq!(ids.len(), 2);
    assert!(base.text().contains("On the pier"));
    assert!(!base.text().contains("Argentique"));
    for (code, title, alt) in [
        ("en", "Film", "B"),
        ("fr", "Argentique", "Deux voiliers"),
        ("es", "Película", "Dos veleros"),
        ("de", "Analogfotografie", "Zwei Segelboote"),
        ("it", "Pellicola", "Due barche a vela"),
    ] {
        let page = get(&app, &format!("/film?lang={code}")).await;
        assert_eq!(shot_ids(page.text()), ids);
        assert!(page.text().contains(&format!(">{title}</h1>")));
        assert!(page.text().contains(&format!(r#"alt="{alt}""#)));
        assert!(!page.text().contains("PRIVATE"));
    }
    let key = format!("film.{}", ids[0]);
    let link = format!("/photo/{key}?lang=fr");
    let shared = get(&app, &link).await;
    shared.check_scripts(&link, true);
    for expected in [
        "<title>Argentique · Robin &amp; Cie</title>",
        "Au bord de la mer",
        "En chemin",
        "Sur la jetée &lt;à marée haute&gt;</p>",
        r#"name="description" content="Sur la jetée &lt;à marée haute&gt;""#,
        r#"property="og:description" content="Le port &amp; la ville""#,
        r#"name="twitter:image:alt" content="Deux voiliers""#,
        r#"itemprop="caption" content="Aube""#,
        r#"itemprop="description" content="Le port &amp; la ville""#,
        r#"aria-label="Voir la photo 1, Deux voiliers""#,
        "<figcaption>Aube</figcaption>",
        "Aube<br>Le port &amp; la ville",
    ] {
        assert!(shared.text().contains(expected), "{expected}");
    }
    let contact = get(&app, &format!("/contact?photo={key}&lang=fr")).await;
    assert!(contact.text().contains("Argentique · Photo 1"));
    assert!(contact.text().contains(r#"alt="Deux voiliers""#));
    let about = get(&app, "/about?lang=fr").await;
    assert!(about.text().contains("<p>Londres</p>"));
    assert!(
        about
            .text()
            .contains(r#"name="description" content="Je photographie la côte.""#)
    );
    for path in ["/?lang=fr", "/sitemap?lang=fr"] {
        assert!(
            get(&app, path)
                .await
                .text()
                .contains("<span>Argentique</span>")
        );
    }
    fs::remove_file(film.join("b.jpg"))?;
    let (cfg, model) = startup_at(&env, root.path()).expect("refresh");
    state.refresh(&cfg, model, 2026)?;
    assert_eq!(get(&app, &link).await.code, 404);
    assert!(
        !get(&app, "/film?lang=fr")
            .await
            .text()
            .contains("Deux voiliers")
    );
    Ok(())
}

#[tokio::test]
async fn multilingual_overrides_respect_existing_text_and_publication() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    for folder in ["film", "other"] {
        let dir = root.path().join("photos").join(folder);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("both.jpg"), JPEG)?;
    }
    let folder = root.path().join("photos/film");
    fs::write(folder.join("雪 #1.jpg"), JPEG)?;
    fs::write(folder.join("IMG_1234.jpg"), JPEG)?;
    fs::write(folder.join("description.txt"), "PRIVATE")?;
    fs::write(
        config.join("appearance.json"),
        json!({"photoText":[
            {"gallery":"film","file":"雪 #1.jpg","alt":"Studio alt","caption":"Studio title"}
        ]})
        .to_string(),
    )?;
    let mut data = json!({"categories":[{"id":"film","layout":"film","title":"Film","description":"",
        "photos":[{"src":"images/other/both.jpg","w":1,"h":1},
                  {"src":"images/film/%E9%9B%AA%20%231.jpg","w":1,"h":1,"alt":"Old","description":"SEO only"}]
    }]});
    let path = config.join("content.json");
    fs::write(&path, data.to_string())?;
    let mut env = Env::empty();
    env.set("SHOW_GALLERY_INTROS", "true");
    let render = |env: &Env| -> std::io::Result<_> {
        let (cfg, model) = startup_at(env, root.path()).expect("site");
        Ok(router_with(AppState::new(&cfg, model, 2026)?))
    };
    let original = get(&render(&env)?, "/film").await;
    data["translations"] = json!({
        "fr":{"galleries":{"film":{"title":"Neige","introduction":"PRIVATE","photos":{
            "both.jpg":{"caption":"PRIVATE"},
            "雪 #1.jpg":{"caption":"Été <&>","alt":" "},
            "IMG_1234.jpg":{"description":"Sur la plage"}
        }}}},
        "it":{"galleries":{"film":{"title":"Neve","photos":{"雪 #1.jpg":{"alt":"La neve"}}}}}
    });
    fs::write(&path, data.to_string())?;
    assert_eq!(
        get(&render(&env)?, "/film?lang=fr").await.body,
        original.body
    );
    env.set("MULTILINGUAL", "true");
    let app = render(&env)?;
    let fr = get(&app, "/film?lang=fr").await;
    assert!(fr.text().contains(r#"alt="Studio alt""#));
    assert!(
        fr.text()
            .contains("<figcaption>Été &lt;&amp;&gt;</figcaption>")
    );
    assert!(fr.text().contains(r#"alt="Sur la plage""#));
    assert!(!fr.text().contains("PRIVATE") && !fr.text().contains("<br>SEO only"));
    let it = get(&app, "/film?lang=it").await;
    assert!(it.text().contains(r#"alt="La neve""#));
    assert!(it.text().contains("<figcaption>Studio title</figcaption>"));
    assert!(it.text().contains("Foto 4 di 4 in Neve"));
    assert_eq!(get(&app, "/config/content.json").await.code, 404);
    // Until a protected copy exists the matching title and alt stay private.
    env.set("PROTECT_ORIGINALS", "unmarked");
    let protected = get(&render(&env)?, "/film?lang=fr").await;
    assert!(!protected.text().contains("Été") && !protected.text().contains("Sur la plage"));
    Ok(())
}

#[tokio::test]
async fn viewer_labels_follow_language_without_changing_photo_identity() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/film");
    fs::create_dir_all(&dir)?;
    for file in ["01-IMG_1234.jpg", "02-pier.jpg"] {
        fs::write(dir.join(file), JPEG)?;
    }
    let mut env = Env::empty();
    env.set("GALLERIES", "film")
        .set("GALLERY_FILM_TITLE", "Sea & Sky")
        .set("MULTILINGUAL", "true");
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, model, 2026)?);
    let english = get(&app, "/film").await;
    let ids = |html: &str| {
        html.split(r#"class="shot" id=""#)
            .skip(1)
            .map(|shot| shot.split_once('"').expect("id").0.to_owned())
            .collect::<Vec<_>>()
    };
    let photos = ids(english.text());
    assert_eq!(photos.len(), 2);
    for (code, position, gallery, next) in [
        ("en", "Photo 1 of 2", "in", "Next photograph"),
        ("fr", "Photo 1 sur 2", "dans", "Photo suivante"),
        ("es", "Foto 1 de 2", "en", "Foto siguiente"),
        ("de", "Foto 1 von 2", "in", "Nächstes Foto"),
        ("it", "Foto 1 di 2", "in", "Foto successiva"),
    ] {
        let path = format!("/film?lang={code}&tracking=discard");
        let page = get(&app, &path).await;
        page.check_scripts(&path, true);
        let html = page.text();
        assert_eq!(ids(html), photos);
        let suffix = if code == "en" {
            String::new()
        } else {
            format!("?lang={code}")
        };
        for id in &photos {
            assert!(html.contains(&format!(r#"class="permalink" href="/film{suffix}#{id}""#)));
        }
        assert!(html.contains(&format!(r#"aria-label="{next}""#)));
        let (photo, detail) = match code {
            "en" => ("Loading photo…", "Loading more detail…"),
            "fr" => ("Chargement de la photo…", "Chargement des détails…"),
            "es" => ("Cargando foto…", "Cargando detalles…"),
            "de" => ("Foto wird geladen…", "Details werden geladen…"),
            "it" => ("Caricamento della foto…", "Caricamento dei dettagli…"),
            _ => unreachable!(),
        };
        assert!(html.contains(&format!(r#"data-loading-photo="{photo}""#)));
        assert!(html.contains(&format!(r#"data-loading-detail="{detail}""#)));
        assert!(html.contains(&format!(
            r#"aria-label="{position} {gallery} Sea &amp; Sky""#
        )));
        assert!(html.contains(&format!(r#"alt="{position}" aria-hidden="true""#)));
        assert!(html.contains(r#"alt="Pier""#));
        assert!(!html.contains("discard"));
    }
    Ok(())
}

#[tokio::test]
async fn multilingual_routes_and_english_fallback() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let folder = root.path().join("photos/film");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("one.jpg"), JPEG)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film");
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, model, 2026)?;
    let app = router_with(state.clone());
    let original = get(&app, "/").await;
    assert_eq!(get(&app, "/film?lang=fr").await.body, original.body);
    assert!(!original.text().contains(r#"class="languages""#));
    assert!(
        original
            .text()
            .contains(r#"aria-label="Favourite this photograph""#)
    );

    env.set("MULTILINGUAL", "true");
    let (cfg, model) = startup_at(&env, root.path()).expect("enabled");
    state.refresh(&cfg, model, 2026)?;
    let english = get(&app, "/").await;
    assert_ne!(english.tag(), original.tag());
    for query in [
        "lang=en",
        "lang=ja",
        "lang=fr&lang=de",
        "lang=fr&%6cang=fr",
        "lang=fr%26x",
        "lang=",
    ] {
        let page = request(
            &app,
            "GET",
            &format!("/film?{query}"),
            &[("accept-language", "fr")],
        )
        .await;
        assert_eq!(page.tag(), english.tag(), "{query}");
    }
    check_variants(&app).await;
    assert_eq!(get(&app, "/healthz?lang=fr").await.body, "ok\n");
    assert_eq!(get(&app, "/unknown?lang=es").await.code, 404);
    Ok(())
}

async fn check_variants(app: &axum::Router) {
    let mut tags = std::collections::HashSet::new();
    for (code, skip, about, map, send) in [
        ("en", "Skip to content", "About", "Site map", "Send"),
        (
            "fr",
            "Aller au contenu",
            "À propos",
            "Plan du site",
            "Envoyer",
        ),
        (
            "es",
            "Saltar al contenido",
            "Acerca de",
            "Mapa del sitio",
            "Enviar",
        ),
        (
            "de",
            "Zum Inhalt springen",
            "Über mich",
            "Sitemap",
            "Senden",
        ),
        (
            "it",
            "Vai al contenuto",
            "Chi sono",
            "Mappa del sito",
            "Invia",
        ),
    ] {
        let suffix = if code == "en" {
            String::new()
        } else {
            format!("?lang={code}")
        };
        let path = format!("/index.html?extra=discard&lang={code}");
        let page = get(app, &path).await;
        page.check_scripts(&path, true);
        assert!(tags.insert(page.tag().to_owned()));
        assert_eq!(page.headers["cache-control"], "no-cache");
        assert_eq!(page.body, get(app, &format!("/film{suffix}")).await.body);
        let html = page.text();
        let (favourites, heart) = match code {
            "fr" => ("Favoris", "Ajouter cette photo aux favoris"),
            "es" => ("Favoritos", "Añadir esta foto a favoritos"),
            "de" => ("Favoriten", "Dieses Foto zu den Favoriten hinzufügen"),
            "it" => ("Preferiti", "Aggiungi questa foto ai preferiti"),
            _ => ("Favourites", "Favourite this photograph"),
        };
        for expected in [
            format!(r#"<html lang="{code}">"#),
            format!(r#"rel="canonical" href="/{suffix}""#),
            format!(r#"href="/about{suffix}">{about}</a>"#),
            format!(r#"href="/sitemap{suffix}">{map}</a>"#),
            format!(r##"href="#page">{skip}</a>"##),
            format!(">{send}</button>"),
            format!("<span>{favourites}</span>"),
            format!(r#"lang="{code}" aria-label="{heart}""#),
            format!(r#"class="saved" role="status" lang="{code}""#),
            format!(r#"action="/contact{suffix}" method="post""#),
            format!(r#"class="permalink" href="/film{suffix}#photo-"#),
            format!(r#"hreflang="{code}" href="/film{suffix}" aria-current="page""#),
        ] {
            assert!(html.contains(&expected), "{expected}");
        }
        assert!(!html.contains("discard"));
        let br = request(app, "GET", &path, &[("accept-encoding", "br")]).await;
        assert_eq!(br.decoded(), page.body);
        let head = request(app, "HEAD", &path, &[("accept-encoding", "br")]).await;
        assert!(head.body.is_empty());
        assert_eq!(head.tag(), br.tag());
        let condition = [("if-none-match", page.tag())];
        assert_eq!(request(app, "GET", &path, &condition).await.code, 304);
        if code != "en" {
            assert_eq!(request(app, "GET", "/", &condition).await.code, 200);
        }
    }
}

#[tokio::test]
#[ignore = "requires Node, Playwright and its browsers"]
async fn multilingual_browsers() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config");
    fs::create_dir(&config)?;
    fs::write(
        config.join("content.json"),
        include_bytes!("../fixtures/translations.json"),
    )?;
    for gallery in ["film", "urban"] {
        let folder = root.path().join("photos").join(gallery);
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("a.jpg"), JPEG)?;
    }
    fs::write(root.path().join("photos/film/b.jpg"), JPEG)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film,urban")
        .set("HOME_PAGE", "covers")
        .set("MULTILINGUAL", "true")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, model, 2026)?);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let status = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .args(["tests/languages.cjs", &url, "--authored"])
            .status()
    })
    .await?;
    server.abort();
    assert!(status?.success());
    Ok(())
}

#[tokio::test]
async fn multilingual_shared_photo_and_enquiry_use_only_published_keys() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let folder = root.path().join("photos/film");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("a.jpg"), JPEG)?;
    let file = folder.join("b.jpg");
    fs::write(&file, JPEG)?;
    let mut env = Env::empty();
    env.set("GALLERIES", "film,urban")
        .set("HOME_PAGE", "covers")
        .set("GALLERY_FILM_TITLE", "Pier & sky")
        .set("MULTILINGUAL", "true")
        .set("PUBLIC_URL", "https://photos.example");
    let (cfg, model) = startup_at(&env, root.path()).expect("config");
    let app = router_with(AppState::new(&cfg, model, 2026)?);
    let home = get(&app, "/?lang=fr").await;
    assert!(
        home.text()
            .contains(r#"class="cover" href="/film?lang=fr""#)
    );
    assert!(home.text().contains(">Galeries</h1>"));
    let gallery = get(&app, "/film?lang=fr&from=discard").await;
    let (path, fragment) = gallery
        .text()
        .split(r#"class="permalink" href=""#)
        .nth(2)
        .expect("second link")
        .split('"')
        .next()
        .expect("href")
        .split_once('#')
        .expect("fragment");
    let key = format!("film.{fragment}");
    assert_eq!(path, format!("/photo/{key}?lang=fr"));
    let shared = get(&app, path).await;
    shared.check_scripts(path, true);
    for expected in [
        format!(r#"rel="canonical" href="https://photos.example{path}""#),
        format!(r#"property="og:url" content="https://photos.example{path}""#),
        format!(r#"class="shot" autofocus id="{fragment}""#),
        format!(r#"hreflang="es" href="/photo/{key}?lang=es#{fragment}""#),
        format!(r#"href="/contact?photo={key}&amp;lang=fr""#),
    ] {
        assert!(shared.text().contains(&expected), "{expected}");
    }
    let inquiry = format!("/contact?lang=de&photo={key}&from=discard");
    let form = get(&app, &inquiry).await;
    assert_eq!(form.headers["cache-control"], "no-store");
    assert!(form.text().contains("Pier &amp; sky · Foto 2"));
    assert!(
        form.text()
            .contains(&format!(r#"href="/film?lang=de#{fragment}""#))
    );
    assert!(
        form.text()
            .contains(&format!(r#"href="/contact?photo={key}&amp;lang=it""#))
    );
    assert!(!form.text().contains("discard"));
    let head = request(&app, "HEAD", &inquiry, &[]).await;
    assert!(head.body.is_empty());
    assert_eq!(head.headers["content-length"], form.body.len().to_string());
    fs::remove_file(file)?;
    assert_eq!(get(&app, path).await.code, 404);
    assert!(!get(&app, &inquiry).await.text().contains(&key));
    Ok(())
}
