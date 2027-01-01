//! The actual route table, including negotiation and revalidation before and after a swap.
use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use darkroom::{AppState, content, jsenv::Env, router, router_with, startup_at};
use flate2::{Compression, write::GzEncoder};
use http_body_util::BodyExt;
use std::io::{Read, Write};
use tower::ServiceExt;

struct Reply {
    code: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl Reply {
    fn check_scripts(&self, path: &str, viewer: bool) {
        let policy = self.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .expect("policy");
        assert_eq!(policy.contains("sha256-"), viewer, "{path}");
        for source in [
            include_str!("../assets/viewer.js"),
            include_str!("../assets/favourites.js"),
        ] {
            assert_eq!(
                self.text().matches(source).count(),
                usize::from(viewer),
                "{path}"
            );
        }
    }

    fn text(&self) -> &str {
        std::str::from_utf8(&self.body).expect("text")
    }

    fn tag(&self) -> &str {
        self.headers[header::ETAG].to_str().expect("tag")
    }

    fn decoded(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        match self
            .headers
            .get(header::CONTENT_ENCODING)
            .map(axum::http::HeaderValue::as_bytes)
        {
            Some(b"br") => brotli::Decompressor::new(&self.body[..], 4096).read_to_end(&mut buf),
            Some(b"gzip") => flate2::read::GzDecoder::new(&self.body[..]).read_to_end(&mut buf),
            None => return self.body.to_vec(),
            _ => panic!("unexpected encoding"),
        }
        .expect("valid compressed body");
        buf
    }
}

async fn request(app: &Router, method: &str, path: &str, fields: &[(&str, &str)]) -> Reply {
    let mut req = Request::builder().uri(path).method(method);
    for &(key, val) in fields {
        req = req.header(key, val);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).expect("request"))
        .await
        .expect("router");
    let (parts, body) = res.into_parts();
    let body = body.collect().await.expect("body").to_bytes();
    let policy = parts.headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .expect("policy");
    let hash = "'sha256-rx64hThXOBgAHImZvMXOIC9Va4epIjZGkqLkdJ2pczs=' 'sha256-fo/mTaO9Sxg+JfUYGFDzOfs3n9vG5yMRR9j6lffYu5c=' ";
    assert_eq!(
        policy.replacen(hash, "", 1),
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; script-src 'inline-speculation-rules'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
    );
    if policy.contains(hash) {
        assert!(matches!(
            parts.status,
            StatusCode::OK | StatusCode::NOT_MODIFIED
        ));
        assert!(!matches!(
            path,
            "/contact" | "/thanks" | "/about" | "/sitemap"
        ));
        if parts.status == StatusCode::OK {
            assert_eq!(
                parts.headers[header::CONTENT_TYPE],
                "text/html; charset=utf-8"
            );
        }
    }
    assert_eq!(parts.headers[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(parts.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        parts.headers[header::REFERRER_POLICY],
        "strict-origin-when-cross-origin"
    );
    assert_eq!(
        parts.headers["permissions-policy"],
        "camera=(), microphone=(), geolocation=()"
    );
    Reply {
        code: parts.status,
        headers: parts.headers,
        body,
    }
}

async fn get(app: &Router, path: &str) -> Reply {
    request(app, "GET", path, &[]).await
}

#[tokio::test]
async fn all_text_routes_support_head_conditional_get_and_three_variants() {
    let state = darkroom::default_state();
    let paths = state.text_paths();
    let app = router_with(state);
    for path in paths {
        let original = get(&app, &path).await;
        let policy = &original.headers[header::CONTENT_SECURITY_POLICY];
        original.check_scripts(&path, original.text().contains("class=\"viewer\""));
        let mut tags = std::collections::HashSet::new();
        for encoding in ["identity", "gzip", "br"] {
            let accept = ("accept-encoding", encoding);
            let response = request(&app, "GET", &path, &[accept]).await;
            assert_eq!(response.code, 200, "{path}");
            assert_eq!(response.headers[header::VARY], "Accept-Encoding");
            assert!(
                !response
                    .headers
                    .contains_key(header::STRICT_TRANSPORT_SECURITY)
            );
            assert_eq!(
                response.headers[header::CONTENT_LENGTH],
                response.body.len().to_string()
            );
            assert_eq!(
                response
                    .headers
                    .get(header::CONTENT_ENCODING)
                    .map_or("identity", |v| v.to_str().expect("token")),
                encoding
            );
            assert_eq!(response.decoded(), original.body);
            let tag = response.tag();
            assert!(tag.starts_with('"') && tag.ends_with('"'));
            assert!(tags.insert(tag.to_owned()));
            let head = request(&app, "HEAD", &path, &[accept]).await;
            assert_eq!(head.code, 200);
            assert_eq!(head.headers, response.headers);
            assert!(head.body.is_empty());
            let matched = request(&app, "GET", &path, &[accept, ("if-none-match", tag)]).await;
            assert_eq!(matched.code, 304);
            assert_eq!(&matched.headers[header::CONTENT_SECURITY_POLICY], policy);
            assert!(matched.body.is_empty());
            for key in [header::VARY, header::ETAG, header::CACHE_CONTROL] {
                assert_eq!(matched.headers[&key], response.headers[key]);
            }
            if response.headers[header::CONTENT_TYPE] == "text/html; charset=utf-8" {
                assert_eq!(response.headers[header::CACHE_CONTROL], "no-cache");
            }
        }
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            if path == "/contact" && method == "POST" {
                continue;
            }
            let wrong = request(&app, method, &path, &[]).await;
            assert_eq!(wrong.code, 405);
            assert_eq!(
                wrong.headers[header::ALLOW],
                if path == "/contact" {
                    "GET, HEAD, POST"
                } else {
                    "GET, HEAD"
                }
            );
            assert_eq!(wrong.text(), "Method Not Allowed");
        }
    }
}

#[tokio::test]
async fn selection_honors_quality_exclusions_wildcards_and_repeated_fields() {
    let app = router();
    for (value, expected) in [
        ("", "identity"),
        ("br;q=0", "identity"),
        ("GZIP, BR", "br"),
        ("br;q=0.002, gzip;q=0.01", "gzip"),
        ("br;q=0, *", "gzip"),
        ("br;q=0.9, identity;q=1", "identity"),
        ("br;q=0.2", "br"),
        ("*;q=0, identity", "identity"),
        ("*;q=0, gzip;q=0.5", "gzip"),
        ("gzip;Q=1.000, br;q=1.1", "gzip"),
        ("br;q=NaN", "identity"),
        ("gzip;q=0.0001", "identity"),
        ("zstd", "identity"),
    ] {
        let r = request(&app, "GET", "/", &[("accept-encoding", value)]).await;
        assert_eq!(r.code, 200);
        assert_eq!(
            r.headers
                .get("content-encoding")
                .map_or("identity", |s| s.to_str().expect("token")),
            expected,
            "{value}"
        );
    }
    let r = request(
        &app,
        "GET",
        "/",
        &[
            ("accept-encoding", "br;q=0"),
            ("accept-encoding", "gzip,br"),
        ],
    )
    .await;
    assert_eq!(r.headers["content-encoding"], "gzip");
    for value in ["*;q=0", "identity;q=0, br;q=0, gzip;q=0"] {
        let r = request(&app, "GET", "/", &[("accept-encoding", value)]).await;
        assert_eq!(r.code, 406);
        assert_eq!(r.headers["vary"], "Accept-Encoding");
    }
}

#[tokio::test]
async fn strong_wire_validators_and_weak_list_comparison() {
    let app = router();
    let plain = get(&app, "/").await;
    let mut gzip = GzEncoder::new(Vec::new(), Compression::best());
    gzip.write_all(&plain.body).expect("gzip");
    let gz = request(&app, "GET", "/", &[("accept-encoding", "gzip")]).await;
    assert_eq!(gzip.finish().expect("gzip"), gz.body);
    let mut br = Vec::new();
    brotli::BrotliCompress(
        &mut plain.body.as_ref(),
        &mut br,
        &brotli::enc::BrotliEncoderParams {
            quality: 11,
            ..Default::default()
        },
    )
    .expect("brotli");
    let compressed = request(
        &app,
        "GET",
        "/",
        &[("accept-encoding", "br"), ("if-none-match", plain.tag())],
    )
    .await;
    assert_eq!(compressed.code, 200);
    assert_eq!(br, compressed.body);
    for candidate in ["*", &format!("\"one,two\", W/{}, \"other\"", plain.tag())] {
        let r = request(
            &app,
            "HEAD",
            "/",
            &[("if-none-match", "\"old\""), ("if-none-match", candidate)],
        )
        .await;
        assert_eq!(r.code, 304);
        assert!(r.body.is_empty());
    }
}

#[tokio::test]
async fn shell_and_gallery_contents_are_in_the_document() {
    let app = router();
    let home = get(&app, "/").await;
    assert_eq!(home.body, get(&app, "/index.html").await.body);
    assert_eq!(home.body, get(&app, "/featured?view=all").await.body);
    let sitemap = get(&app, "/sitemap").await;
    let defaults: serde_json::Value = serde_json::from_str(content::DEFAULTS_JSON).expect("model");
    for category in defaults["categories"].as_array().expect("galleries") {
        let id = category["id"].as_str().expect("id");
        let title = category["title"].as_str().expect("title");
        let page = get(&app, &format!("/{id}")).await;
        assert!(sitemap.text().contains(&format!("href=\"/{id}\"")));
        assert!(
            page.text()
                .contains(&format!("<section class=\"gallery\" data-gallery=\"{id}\""))
        );
        assert!(
            page.text()
                .contains(&format!("href=\"/{id}\" aria-current=\"page\""))
        );
        assert!(
            page.text()
                .contains(&format!("<title>{title} · [Your Name]</title>"))
        );
        assert!(
            page.text()
                .contains(&format!("aria-label=\"{title} gallery\""))
        );
        assert!(
            page.text()
                .contains(category["tagline"].as_str().expect("intro"))
        );
        assert_eq!(
            page.text().matches("<figure class=\"ph\"").count(),
            category["photos"].as_array().expect("photos").len()
        );
    }
    for fragment in [
        "<html lang=\"en\">",
        "name=\"viewport\"",
        "name=\"theme-color\"",
        "name=\"description\"",
        "<nav aria-label=\"Galleries\">",
        "aria-hidden=\"true\"",
        ":focus-visible",
        "prefers-reduced-motion",
        "popovertarget=\"panel-about\"",
        "popovertarget=\"panel-contact\"",
        "popovertarget=\"menu\"",
        "animation-timeline: scroll(root)",
        "<style>",
        "font-display: swap",
        "crossorigin",
        "fetchpriority=\"high\"",
        r#"<script type="speculationrules">{"prerender":[{"where":{"selector_matches":"nav a:not([aria-current])"},"eagerness":"moderate"}]}</script>"#,
    ] {
        assert!(home.text().contains(fragment), "{fragment}");
    }
    assert!(
        get(&app, "/about")
            .await
            .text()
            .contains("loading=\"lazy\"")
    );
    let contact = get(&app, "/contact").await;
    // The shared stylesheet also contains :disabled selectors.
    let (_, form) = contact.text().split_once("<form ").expect("contact form");
    let (form, _) = form.split_once("</form>").expect("closing form tag");
    assert!(form.contains("method=\"post\""));
    assert!(form.contains("aria-hidden=\"true\""));
    assert!(!form.contains("disabled"));
    assert!(get(&app, "/thanks").await.text().contains("Thank you"));
}

#[tokio::test]
async fn assets_and_unknown_paths() {
    let app = router();
    let home = get(&app, "/").await;
    let url = home
        .text()
        .split_once("rel=\"preload\" href=\"")
        .expect("font")
        .1
        .split('"')
        .next()
        .expect("path");
    assert!(url.starts_with("/assets/InterVariable."));
    let font = get(&app, url).await;
    assert_eq!(font.headers["content-type"], "font/woff2");
    assert!(font.body.starts_with(b"wOF2"));
    assert_eq!(
        font.headers["cache-control"],
        "public, max-age=31536000, immutable"
    );
    let icon = get(&app, "/favicon.ico").await;
    assert_eq!(icon.headers["content-type"], "image/png");
    assert_eq!(icon.headers["cache-control"], "public, max-age=86400");
    assert_eq!(icon.body.as_ref(), include_bytes!("../../assets/icon.png"));
    assert_eq!(icon.body, get(&app, "/favicon.png").await.body);
    for path in [
        "/../featured",
        "/%2e%2e/about",
        "/assets/..%2ficon.png",
        "//etc/passwd",
        "/assets/%2Fetc%2Fpasswd",
        "/assets/InterVariable.wrong.woff2",
        "/%zz",
    ] {
        let r = request(
            &app,
            "GET",
            path,
            &[("if-none-match", "*"), ("accept-encoding", "br")],
        )
        .await;
        assert_eq!(r.code, 404, "{path}");
        assert_eq!(r.headers["content-type"], "text/plain; charset=utf-8");
        assert_eq!(r.decoded(), b"Not Found");
    }
}

#[tokio::test]
async fn typography_limits_assets_and_preloads_to_the_selected_pair() {
    let root = tempfile::tempdir().expect("root");
    for (preset, heading, body) in [
        ("modern", "Inter", "Inter"),
        ("editorial", "Playfair Display", "Source Sans 3"),
        (" GaLLeRy ", "Cormorant Garamond", "Inter"),
        ("scandinavian", "Manrope", "Manrope"),
        ("cinematic", "Bodoni Moda", "DM Sans"),
        ("documentary", "Libre Baskerville", "Source Sans 3"),
        ("analog", "Space Grotesk", "IBM Plex Mono"),
        ("natural", "Lora", "Nunito Sans"),
        (
            "</style><script>untrustedPreset()</script>",
            "Inter",
            "Inter",
        ),
    ] {
        let mut env = Env::empty();
        env.set("TYPOGRAPHY", preset).set("GALLERIES", "featured");
        let (cfg, model) = startup_at(&env, root.path()).expect("startup");
        let state = AppState::new(&cfg, model, 2026).expect("site");
        let app = router_with(state);
        let page = get(&app, "/").await;
        let html = page.text();
        assert!(!html.contains("untrustedPreset"));
        assert!(html.contains(&format!("--heading: '{heading}',")));
        assert!(html.contains(&format!("--font: '{body}',")));
        let mut families = vec![heading, body];
        families.dedup();
        assert_eq!(html.matches("@font-face").count(), families.len());
        assert_eq!(html.matches("as=\"font\"").count(), families.len());
        assert_eq!(html.contains("InterVariable"), families.contains(&"Inter"));
        for family in families {
            let slug = family.to_ascii_lowercase().replace(' ', "-");
            let (stem, notice) = if family == "Inter" {
                ("InterVariable", "Inter")
            } else {
                (slug.as_str(), slug.as_str())
            };
            let prefix = format!("/assets/{stem}.");
            let start = html.find(&prefix).expect("selected font");
            let url = html[start..].split('"').next().expect("path");
            assert!(html.contains(&format!(
                "href=\"{url}\" as=\"font\" type=\"font/woff2\" crossorigin"
            )));
            assert!(html.contains(&format!("src: url(\"{url}\")")));
            let font = get(&app, url).await;
            assert!(font.body.starts_with(b"wOF2"));
            assert_eq!(font.headers["content-type"], "font/woff2");
            assert_eq!(
                font.headers["cache-control"],
                "public, max-age=31536000, immutable"
            );
            assert_eq!(url, format!("{prefix}{}.woff2", &font.tag()[1..33]));
            let licence = get(&app, &format!("/assets/{notice}-OFL.txt")).await;
            assert!(licence.text().contains("SIL OPEN FONT LICENSE Version 1.1"));
        }
    }
}

#[tokio::test]
async fn swaps_replace_routes_and_all_three_wire_validators() {
    let root = tempfile::tempdir().expect("root");
    let mut env = Env::empty();
    env.set("GALLERIES", "film,film,urban")
        .set("HSTS_ENABLED", "true");
    let (cfg, content) = startup_at(&env, root.path()).expect("startup");
    std::fs::create_dir_all(&cfg.config_dir).expect("config");
    let state = AppState::new(&cfg, content, 2026).expect("build");
    let app = router_with(state.clone());
    let first = get(&app, "/").await;
    assert_eq!(first.body, get(&app, "/film").await.body);
    let revision = |page: &Reply| {
        page.text()
            .split_once(r#"data-revision=""#)
            .expect("public gallery revision")
            .1
            .split_once('"')
            .expect("end of revision")
            .0
            .to_owned()
    };
    assert_eq!(revision(&first).len(), 64);
    assert_eq!(
        first.headers["strict-transport-security"],
        "max-age=31536000"
    );
    let (desktop, mobile) = first
        .text()
        .split_once("<button class=\"menu\"")
        .expect("mobile menu");
    for nav in [desktop, mobile] {
        assert_eq!(nav.matches("href=\"/film\"").count(), 1);
    }
    let mut old = Vec::new();
    for encoding in ["identity", "br", "gzip"] {
        old.push((
            encoding,
            request(&app, "GET", "/", &[("accept-encoding", encoding)])
                .await
                .tag()
                .to_owned(),
        ));
    }
    let (_, content) = startup_at(&env, root.path()).expect("startup");
    state.refresh(&cfg, content, 2027).expect("midnight");
    // The wire ETag below changes with the footer, but the viewer should
    // keep the same DOM when the published gallery hasn't changed.
    assert_eq!(revision(&first), revision(&get(&app, "/film").await));
    for (encoding, tag) in old {
        for method in ["GET", "HEAD"] {
            let rejected = request(
                &app,
                method,
                "/",
                &[("accept-encoding", encoding), ("if-match", &tag)],
            )
            .await;
            assert_precondition_failed(&rejected);
        }
        let new = request(
            &app,
            "GET",
            "/",
            &[("accept-encoding", encoding), ("if-none-match", &tag)],
        )
        .await;
        assert_eq!(new.code, 200);
        assert_ne!(tag, new.tag());
        assert!(
            String::from_utf8(new.decoded())
                .expect("text")
                .contains("© 2027")
        );
    }
    std::fs::write(cfg.content_json(), r#"{"name":"</title><script>x</script>","categories":[{"id":"lake","title":"Lake","layout":"film","photos":[]}],"socials":[{"type":"link","url":"javascript:alert(1)"}]}"#).expect("model");
    let (_, content) = startup_at(&env, root.path()).expect("startup");
    state.refresh(&cfg, content, 2027).expect("reload");
    assert_eq!(get(&app, "/film").await.code, 404);
    let lake = get(&app, "/lake").await;
    lake.check_scripts("/lake", true);
    assert!(lake.text().contains("No photos yet"));
    assert!(!lake.text().contains(r#"class="shot""#));
    assert_ne!(revision(&lake), revision(&first));
    assert!(
        !get(&app, "/contact")
            .await
            .text()
            .contains("data-revision=")
    );
    assert!(lake.text().contains("&lt;script&gt;"));
    assert!(!get(&app, "/about").await.text().contains("javascript:"));
    assert!(state.text_paths().contains(&"/lake".to_owned()));
    assert!(!state.text_paths().contains(&"/urban".to_owned()));
}

#[test]
fn override_ids_cannot_shadow_routes_or_introduce_path_syntax() {
    let root = tempfile::tempdir().expect("root");
    std::fs::create_dir(root.path().join("config")).expect("config");
    for id in [
        "about",
        "healthz",
        "../film",
        "//other.test",
        "a?b",
        "%2f",
        "content.js",
    ] {
        std::fs::write(
            root.path().join("config/content.json"),
            format!(
                r#"{{"categories":[{{"id":"{id}","title":"x","layout":"film","photos":[]}}]}}"#
            ),
        )
        .expect("config");
        assert!(startup_at(&Env::empty(), root.path()).is_err(), "{id}");
    }
}

#[tokio::test]
async fn about_renders_named_decorative_icons_for_every_configured_social() {
    let socials = [
        ("INSTAGRAM", "Instagram"),
        ("X", "X"),
        ("FACEBOOK", "Facebook"),
        ("LINKEDIN", "LinkedIn"),
        ("BEHANCE", "Behance"),
        ("FLICKR", "Flickr"),
        ("YOUTUBE", "YouTube"),
        ("500PX", "500px"),
        ("LINKTREE", "Linktree"),
        ("EMAIL", "Email"),
    ];
    let root = tempfile::tempdir().expect("root");
    let mut env = Env::empty();
    let web_url = "https://example.test/profile?a=1&b=2";
    for (kind, _) in socials {
        env.set(&format!("SOCIAL_{kind}"), web_url);
    }
    env.set("SOCIAL_EMAIL", "MAILTO:photo@example.test");
    let (cfg, model) = startup_at(&env, root.path()).expect("model");
    let app = router_with(AppState::new(&cfg, model, 2026).expect("site"));
    for path in ["/about", "/"] {
        let page = get(&app, path).await;
        assert_eq!(page.code, 200);
        let (_, list) = page
            .text()
            .split_once(r#"<ul class="socials" role="list">"#)
            .expect("social list");
        let (list, _) = list.split_once("</ul>").expect("end of list");
        let mut links = list.split("<li>").skip(1);
        for (kind, name) in socials {
            let href = if kind == "EMAIL" {
                "mailto:photo@example.test"
            } else {
                "https://example.test/profile?a=1&amp;b=2"
            };
            let link = links.next().expect("social link");
            assert!(link.starts_with(&format!(r#"<a href="{href}" aria-label="{name}"><svg "#)));
            assert!(link.contains(r#"aria-hidden="true" focusable="false" viewBox="0 0 24 24""#));
            assert!(link.contains(r#"stroke="currentColor""#));
            assert!(link.ends_with("</svg></a></li>"));
        }
        assert_eq!(links.next(), None);
    }
}

#[tokio::test]
async fn about_escapes_unknown_social_labels_and_omits_empty_lists() {
    let root = tempfile::tempdir().expect("root");
    let config = root.path().join("config");
    std::fs::create_dir(&config).expect("config");
    let rejected = serde_json::json!([
        {"type": "instagram", "url": "javascript:alert(1)"},
        {"type": "email", "url": "invalid-email"},
        {"type": "portfolio", "url": "//example.test"}
    ]);

    for (socials, visible) in [
        (serde_json::json!([]), false),
        (rejected.clone(), false),
        (
            serde_json::json!([
                rejected[0], rejected[1], rejected[2],
                {"type": "<Portfolio> & prints", "url": "HTTPS://Example.TEST"}
            ]),
            true,
        ),
    ] {
        std::fs::write(
            config.join("content.json"),
            serde_json::json!({ "socials": socials }).to_string(),
        )
        .expect("override");
        let (cfg, model) = startup_at(&Env::empty(), root.path()).expect("model");
        let app = router_with(AppState::new(&cfg, model, 2026).expect("site"));
        for path in ["/about", "/"] {
            let page = get(&app, path).await;
            assert_eq!(page.code, 200);
            assert_eq!(page.text().contains(r#"class="socials""#), visible);
            assert!(!page.text().contains("javascript:alert"));
            assert!(!page.text().contains("invalid-email"));
            if visible {
                assert!(page.text().contains(concat!(
                    r#"<ul class="socials" role="list">"#,
                    r#"<li><a href="https://example.test/">&lt;Portfolio&gt; &amp; prints</a></li>"#,
                    "</ul>",
                )));
            }
        }
    }
}

/// Stable HTML covering the shell, escaping, complete configured photo list and form semantics.
/// Exclude bundled assets. Regenerate with `UPDATE_GOLDEN=1 cargo test --test pages`.
#[tokio::test]
async fn static_page_goldens() {
    let root = tempfile::tempdir().expect("root");
    let mut env = Env::empty();
    env.set("SITE_NAME", "Black & White")
        .set("SITE_SLOGAN", "Near < far");
    let config = root.path().join("config");
    std::fs::create_dir(&config).expect("config");
    std::fs::write(config.join("content.json"), r#"{
        "categories": [{
            "id":"coast", "layout":"film", "title":"Coast", "tagline":"Between tides",
            "photos":[
                {"src":"assets/placeholders/tile-1.svg","w":900,"h":600,"alt":"Pier","placeholder":true},
                {"src":"assets/placeholders/tile-3.svg","w":600,"h":900,"alt":"Boat","caption":"Sail & sky"}
            ]
        }]
    }"#).expect("override");
    let (cfg, model) = startup_at(&env, root.path()).expect("model");
    let app = router_with(AppState::new(&cfg, model, 2026).expect("site"));
    for id in ["coast", "contact"] {
        let page = get(&app, &format!("/{id}")).await;
        let (start, rest) = page.text().split_once("<style>").expect("inline CSS");
        let (_, end) = rest.split_once("</style>").expect("style end");
        let html = format!("{start}<style>/* bundled CSS */</style>{end}\n")
            .replace(
                include_str!("../assets/favourites.js"),
                "/* bundled favourites */",
            )
            .replace(include_str!("../assets/viewer.js"), "/* bundled viewer */")
            .replace("><", ">\n<");
        let path = format!("tests/golden/{id}.html");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, &html).expect("write golden");
        }
        assert_eq!(std::fs::read_to_string(path).expect("golden"), html);
    }
}

fn assert_precondition_failed(reply: &Reply) {
    assert_eq!(reply.code, 412);
    assert!(reply.body.is_empty());
    assert_eq!(reply.headers[header::CONTENT_LENGTH], "0");
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(reply.headers[header::VARY], "Accept-Encoding");
    assert!(!reply.headers.contains_key(header::CONTENT_ENCODING));
}

#[tokio::test]
async fn if_match_requires_the_selected_strong_validator_before_revalidation() {
    let app = router();
    let identity = get(&app, "/").await;
    let coding = ("accept-encoding", "br");
    let selected = request(&app, "GET", "/", &[coding]).await;
    let tag = selected.tag();
    let weak = format!("W/{tag}");
    let list = format!("\"one,two\", {weak}, {tag}, \"next\"");
    for method in ["GET", "HEAD"] {
        for candidate in ["*", tag, &list] {
            let r = request(&app, method, "/", &[coding, ("if-match", candidate)]).await;
            assert_eq!(r.code, 200);
            assert_eq!(r.headers, selected.headers);
            if method == "HEAD" {
                assert!(r.body.is_empty());
            } else {
                assert_eq!(r.body, selected.body);
            }
        }
        for candidate in [&weak, "\"old\"", identity.tag(), "\"a\", W/\"other\""] {
            for none_match in [tag, "*", "\"unrelated\""] {
                let r = request(
                    &app,
                    method,
                    "/",
                    &[
                        coding,
                        ("if-none-match", none_match),
                        ("if-match", candidate),
                    ],
                )
                .await;
                assert_precondition_failed(&r);
            }
        }
        let matched = request(
            &app,
            method,
            "/",
            &[
                coding,
                ("if-match", "\"old\""),
                ("if-match", tag),
                ("if-none-match", &weak),
            ],
        )
        .await;
        assert_eq!(matched.code, 304);
        assert!(matched.body.is_empty());
        assert_eq!(
            matched.headers[header::CONTENT_LENGTH],
            selected.body.len().to_string()
        );
        assert_eq!(matched.tag(), tag);
    }
    let stale = ("if-match", "\"stale\"");
    assert_eq!(request(&app, "GET", "/missing", &[stale]).await.code, 404);
    assert_eq!(request(&app, "POST", "/", &[stale]).await.code, 405);
    assert_eq!(
        request(&app, "GET", "/", &[stale, ("accept-encoding", "*;q=0")])
            .await
            .code,
        406
    );
}

fn png_icon(pixel: [u8; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().expect("PNG header");
        writer.write_image_data(&pixel).expect("pixels");
        writer.finish().expect("PNG end");
    }
    bytes
}

#[tokio::test]
async fn appearance_snapshot_covers_static_pages_enquiries_and_logo_cache() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("config");
    std::fs::create_dir(&dir)?;
    let path = dir.join("logo.png");
    let appearance = dir.join("appearance.json");
    std::fs::write(&appearance, include_bytes!("../../appearance.example.json"))?;
    std::fs::write(&path, png_icon([1, 2, 3]))?;
    let mut env = Env::empty();
    env.set("GALLERIES", "featured,film")
        .set("CORNER_RADIUS", "0");
    let (cfg, content) = startup_at(&env, root.path()).expect("example is valid");
    let state = AppState::new(&cfg, content.clone(), 2026)?;
    let app = router_with(state.clone());
    let page = get(&app, "/").await;
    let html = page.text();
    assert!(html.contains("--gap:16px"));
    let enquiry = html
        .split_once("href=\"/contact?photo=")
        .expect("photo")
        .1
        .split('"')
        .next()
        .expect("key");
    let form = format!("/contact?photo={enquiry}");
    let logo = html
        .split_once("class=\"brand__logo\" src=\"")
        .expect("logo")
        .1
        .split('"')
        .next()
        .expect("url");
    for route in [
        "/", "/film", "/about", "/contact", "/thanks", "/sitemap", &form,
    ] {
        let response = get(&app, route).await;
        assert_eq!(response.code, 200, "{route}");
        for expected in [
            "--heading: 'Cormorant Garamond'",
            "name=\"theme-color\" content=\"#05111d\"",
            "--bg: #05111d",
            "--corner-radius: 0px",
            "--gallery-spacing: 16px",
            "--name-size: 24px",
            "--logo-size: 56px",
            &format!("src=\"{logo}\" alt=\"\""),
        ] {
            assert!(response.text().contains(expected), "{route}: {expected}");
        }
    }
    for route in [
        "/logo.png",
        "/appearance.json",
        "/config/appearance.json",
        "/config/logo.png",
    ] {
        assert_eq!(get(&app, route).await.code, 404);
    }
    let image = get(&app, logo).await;
    assert_eq!(image.body, png_icon([1, 2, 3]));
    assert_eq!(logo, format!("/assets/logo.{}.png", &image.tag()[1..33]));
    assert_eq!(image.headers["content-type"], "image/png");
    assert_eq!(
        image.headers["cache-control"],
        "public, max-age=31536000, immutable"
    );

    std::fs::write(&path, png_icon([4, 5, 6]))?;
    std::fs::write(&appearance, "{}")?;
    state.refresh(&cfg, content, 2027)?;
    let refreshed = get(&app, "/").await;
    assert!(refreshed.text().contains(logo));
    assert!(refreshed.text().contains("Cormorant Garamond"));
    assert_eq!(get(&app, logo).await.body, image.body);
    let (cfg, content) = startup_at(&env, root.path()).expect("restart");
    let app = router_with(AppState::new(&cfg, content, 2027)?);
    let restarted = get(&app, "/").await;
    assert_ne!(restarted.tag(), refreshed.tag());
    assert!(restarted.text().contains("/assets/logo."));
    assert!(!restarted.text().contains(logo));
    assert!(!restarted.text().contains("Cormorant Garamond"));
    assert_eq!(get(&app, logo).await.code, 404);
    Ok(())
}

#[tokio::test]
async fn invalid_icons_preserve_only_the_icon_until_a_valid_replacement() {
    let root = tempfile::tempdir().expect("root");
    let env = Env::empty();
    let (cfg, model) = startup_at(&env, root.path()).expect("startup");
    std::fs::create_dir_all(&cfg.config_dir).expect("config");
    let path = cfg.config_dir.join("favicon.png");
    let first = png_icon([12, 34, 56]);
    std::fs::write(&path, &first).expect("valid mounted icon");
    let state = AppState::new(&cfg, model, 2026).expect("first generation");
    let app = router_with(state.clone());
    let page = get(&app, "/").await;
    let icon = get(&app, "/favicon.png").await;
    assert_eq!(icon.body, first);
    let next = png_icon([77, 88, 99]);
    let mut bad_crc = next.clone();
    let last = bad_crc.last_mut().expect("IEND checksum");
    *last ^= 1;
    let mut trailing = next.clone();
    trailing.push(0);
    let aliases = ["/favicon.png", "/favicon.ico"];
    std::fs::write(cfg.content_json(), r#"{"name":"Next site"}"#).expect("changed model");
    let (_, changed) = startup_at(&env, root.path()).expect("new model");
    for invalid in [
        &[][..],
        b"not a PNG",
        &next[..8],
        &next[..next.len() / 2],
        &next[..next.len() - 12],
        &next[..next.len() - 1],
        &bad_crc,
        &trailing,
    ] {
        std::fs::write(&path, invalid).expect("incomplete edit");
        state
            .refresh(&cfg, changed.clone(), 2027)
            .expect("valid page update");
        let updated = get(&app, "/").await;
        assert_ne!(updated.tag(), page.tag());
        assert!(updated.text().contains("Next site"));
        assert!(updated.text().contains("© 2027"));
        for alias in aliases {
            let served = get(&app, alias).await;
            assert_eq!(served.body, first);
            assert_eq!(served.tag(), icon.tag());
            let cached = request(&app, "GET", alias, &[("if-none-match", icon.tag())]).await;
            assert_eq!(cached.code, 304);
        }
    }
    std::fs::remove_file(&path).expect("replace broken file");
    std::fs::create_dir(&path).expect("unreadable icon");
    state
        .refresh(&cfg, changed.clone(), 2028)
        .expect("year rollover");
    let rollover = get(&app, "/").await;
    assert!(rollover.text().contains("© 2028"));
    for alias in aliases {
        let served = get(&app, alias).await;
        assert_eq!(served.tag(), icon.tag());
        assert_eq!(served.body, first);
    }
    std::fs::remove_dir(&path).expect("remove directory");
    std::fs::write(&path, &next).expect("complete edit");
    state
        .refresh(&cfg, changed.clone(), 2028)
        .expect("recovery");
    assert_eq!(get(&app, "/").await.tag(), rollover.tag());
    for alias in aliases {
        let served = request(&app, "GET", alias, &[("if-none-match", icon.tag())]).await;
        assert_eq!(served.code, 200);
        assert_eq!(served.body, next);
        assert_ne!(served.tag(), icon.tag());
        assert_precondition_failed(
            &request(&app, "HEAD", alias, &[("if-match", icon.tag())]).await,
        );
    }
    std::fs::remove_file(&path).expect("remove override");
    state
        .refresh(&cfg, changed, 2028)
        .expect("restore bundled PNG");
    for alias in aliases {
        assert_eq!(
            get(&app, alias).await.body.as_ref(),
            include_bytes!("../../assets/icon.png")
        );
    }
}

#[tokio::test]
async fn broken_optional_icon_at_startup_uses_bundled_bytes_for_both_aliases() {
    let root = tempfile::tempdir().expect("root");
    let (cfg, content) = startup_at(&Env::empty(), root.path()).expect("startup");
    let path = cfg.config_dir.join("favicon.png");
    std::fs::create_dir_all(&path).expect("directory in place of file");
    for directory in [true, false] {
        if !directory {
            std::fs::remove_dir(&path).expect("replace directory");
            std::fs::write(&path, []).expect("empty icon");
        }
        let app = router_with(AppState::new(&cfg, content.clone(), 2026).expect("site"));
        let original = get(&router(), "/favicon.png").await;
        for alias in ["/favicon.png", "/favicon.ico"] {
            let served = get(&app, alias).await;
            assert_eq!(served.code, 200);
            assert_eq!(served.tag(), original.tag());
            assert_eq!(served.body, original.body);
        }
    }
}

#[path = "pages/discovery.rs"]
mod discovery;
#[path = "pages/downloads.rs"]
mod downloads;
#[path = "pages/languages.rs"]
mod languages;
#[path = "pages/seo.rs"]
mod seo;
#[path = "pages/upgrade.rs"]
mod upgrade;
