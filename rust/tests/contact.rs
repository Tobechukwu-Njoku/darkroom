//! Both paths run through the production router. SMTP never leaves loopback.
use std::{net::SocketAddr, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderMap, Request, header},
};
use darkroom::{AppState, jsenv::Env, router_with, startup_at};
use http_body_util::BodyExt;
use mailparse::{MailHeaderMap, addrparse_header, parse_mail};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use tower::ServiceExt;

const API: &str = "/api/contact";
const FORM: &str = "/contact";
const VALID: &str = r#"{"name":"Sam","email":"visitor@example.org","message":"Print?"}"#;
const ENCODED: &str = "name=Sam&email=visitor%40example.org&message=Print%3F";
const PEER: &str = "10.0.0.2:9000";
const LIMIT: &str = "Too many messages. Please try again later.";

fn app(env: &Env) -> Router {
    let root = tempfile::tempdir().expect("site");
    let (cfg, model) = startup_at(env, root.path()).expect("config");
    router_with(AppState::new(&cfg, model, 2026).expect("state"))
}

struct Reply(u16, HeaderMap, String);

async fn request(router: &Router, request: Request<Body>) -> Reply {
    let response = router.clone().oneshot(request).await.expect("router");
    let (parts, body) = response.into_parts();
    assert_eq!(parts.headers[header::CACHE_CONTROL], "no-store");
    assert!(
        parts.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .expect("policy")
            .contains("form-action 'self'")
    );
    Reply(
        parts.status.as_u16(),
        parts.headers,
        String::from_utf8(body.collect().await.expect("body").to_bytes().to_vec()).expect("text"),
    )
}

async fn post(router: &Router, path: &str, data: &str) -> Reply {
    let mime = if path.split('?').next() == Some(API) {
        "application/json"
    } else {
        "application/x-www-form-urlencoded; charset=UTF-8"
    };
    request(
        router,
        Request::post(path)
            .header(header::CONTENT_TYPE, mime)
            .header(header::HOST, "untrusted.invalid")
            .header("x-forwarded-host", "proxy.invalid")
            .extension(ConnectInfo(PEER.parse::<SocketAddr>().expect("peer")))
            .body(Body::from(data.to_owned()))
            .expect("request"),
    )
    .await
}

fn error(reply: &Reply, status: u16, message: &str) {
    assert_eq!(reply.0, status);
    assert_eq!(reply.1[header::CONTENT_TYPE], "application/json");
    assert_eq!(reply.2, json!({"error":message}).to_string());
}

#[tokio::test]
async fn methods_body_limits_and_malformed_input() {
    let site = app(&Env::empty());
    for method in ["GET", "PUT", "OPTIONS", "DELETE"] {
        let reply = request(
            &site,
            Request::builder()
                .uri(API)
                .method(method)
                .body(Body::empty())
                .expect("request"),
        )
        .await;
        error(&reply, 405, "Method not allowed");
        assert_eq!(reply.1[header::ALLOW], "POST");
    }
    let prefix = r#"{"company":"x","message":""#;
    let suffix = r#""}"#;
    let exact = format!(
        "{prefix}{}{suffix}",
        "🙂".repeat((20000 - prefix.len() - suffix.len()) / 2)
    );
    let exact = format!(
        "{exact}{}",
        " ".repeat(20000 - exact.encode_utf16().count())
    );
    assert_eq!(post(&site, API, &exact).await.2, r#"{"ok":true}"#);
    for data in ["{".into(), format!("{exact} "), " ".repeat(80001)] {
        error(&post(&site, API, &data).await, 400, "Bad request");
    }
    let form = format!("company={}", "%41".repeat(20_000 - "company=".len()));
    assert_eq!(post(&site, FORM, &form).await.0, 303);
    for data in [
        format!("{form}x"),
        "x".repeat(20001),
        // A decoded form under 20,000 UTF-16 units can still exceed the wire cap.
        format!("company={}", "%E6%97%A5".repeat(8889)),
    ] {
        let reply = post(&site, FORM, &data).await;
        assert_eq!(reply.0, 200);
        assert!(reply.2.contains("<li>Bad request</li>"));
    }
    let reply = request(
        &site,
        Request::post(FORM)
            .header("content-type", "application/json")
            .body(Body::from(VALID))
            .expect("request"),
    )
    .await;
    assert!(reply.2.contains("<li>Bad request</li>"));
}

#[tokio::test]
async fn multilingual_form_keeps_language_on_errors_and_redirects() {
    let mut env = Env::empty();
    env.set("MULTILINGUAL", "true").set("GALLERIES", "film");
    let site = app(&env);
    let path = "/contact?lang=it&extra=discard";
    let form = post(&site, path, "name=Sam&message=Print%3F").await;
    assert_eq!(form.0, 200);
    for expected in [
        r#"<html lang="it">"#,
        r#"<form action="/contact?lang=it" method="post" novalidate>"#,
        r#"<li id="email-error">Inserisci un indirizzo email valido.</li>"#,
        r#"value="Sam""#,
        "Print?</textarea>",
        ">Invia</button>",
    ] {
        assert!(form.2.contains(expected), "{expected}");
    }
    assert!(!form.2.contains("discard"));
    for (target, thanks) in [
        (path, "/thanks?lang=it"),
        ("/contact?lang=en", "/thanks"),
        ("/contact?lang=de&lang=fr", "/thanks"),
    ] {
        let reply = post(&site, target, "company=bot").await;
        assert_eq!(reply.0, 303);
        assert_eq!(reply.1[header::LOCATION], thanks);
    }
}

#[tokio::test]
async fn multilingual_failures_share_one_limit_and_keep_json_in_english() {
    let mut env = Env::empty();
    env.set("MULTILINGUAL", "true").set("GALLERIES", "film");
    let site = app(&env);
    let key = enquiry_key(&site).await;
    let api = "/api/contact?lang=fr";
    error(&post(&site, api, "{").await, 400, "Bad request");
    error(
        &post(&site, api, "{}").await,
        400,
        "Please fill in every field.",
    );
    for (code, malformed, unavailable, missing) in [
        (
            "en",
            "Bad request",
            "Messages can't be sent",
            "Some favourites are unavailable",
        ),
        (
            "fr",
            "Requête incorrecte",
            "L’envoi de messages",
            "Certains favoris sont indisponibles",
        ),
        (
            "es",
            "Solicitud incorrecta",
            "Ahora mismo no se pueden",
            "Algunos favoritos no están disponibles",
        ),
        (
            "de",
            "Ungültige Anfrage",
            "Der Nachrichtenversand",
            "Einige Favoriten sind nicht verfügbar",
        ),
        (
            "it",
            "Richiesta non valida",
            "Al momento non è possibile",
            "Alcuni preferiti non sono disponibili",
        ),
    ] {
        let path = format!("/contact?lang={code}");
        let bad = post(&site, &path, &"x".repeat(20001)).await;
        assert!(bad.2.contains(&format!("<li>{malformed}</li>")));
        let stale = format!("{ENCODED}&favourite={key}&favourite=absent");
        let partial = post(&site, &path, &stale).await;
        assert_eq!(partial.2.matches(r#"role="alert""#).count(), 1);
        let summary = partial
            .2
            .split_once(r#"<ul class="errors""#)
            .expect("error summary")
            .1
            .split_once("</ul>")
            .expect("end of summary")
            .0;
        assert!(summary.contains("autofocus") && summary.contains(missing));
        assert_eq!(partial.2.matches(missing).count(), 1);
        assert!(
            partial
                .2
                .contains(&format!(r#"name="favourite" value="{key}""#))
        );
        assert!(!partial.2.contains("absent"));
        let off = post(&site, &path, ENCODED).await;
        assert!(off.2.contains(unavailable) && off.2.contains("Print?</textarea>"));
    }
    error(&post(&site, api, VALID).await, 429, LIMIT);
    for (code, limited) in [
        ("en", LIMIT),
        ("fr", "Trop de messages."),
        ("es", "Demasiados mensajes."),
        ("de", "Zu viele Nachrichten."),
        ("it", "Troppi messaggi."),
    ] {
        let path = format!("/contact?lang={code}");
        assert!(post(&site, &path, ENCODED).await.2.contains(limited));
    }
}

#[tokio::test]
async fn multilingual_photo_enquiries_keep_identity_through_refusal_and_retry() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("loopback");
    let mut env = smtp_env(&listener);
    env.set("SMTP_SECURE", "false")
        .set("MULTILINGUAL", "true")
        .set("GALLERIES", "film");
    let rejecting = app(&env);
    let accepting = app(&env);
    let key = enquiry_key(&accepting).await;
    let data = format!("{ENCODED}&photo={key}");
    for (suffix, failure) in [
        ("", "Your message could not be sent."),
        ("?lang=fr", "Impossible d’envoyer votre message."),
        ("?lang=es", "No se ha podido enviar tu mensaje."),
        ("?lang=de", "Deine Nachricht konnte nicht gesendet werden."),
        (
            "?lang=it",
            "Non è stato possibile inviare il tuo messaggio.",
        ),
    ] {
        let path = format!("/contact{suffix}");
        let (failed, _) = exchange(&rejecting, &listener, &path, &data, true).await;
        assert_eq!(failed.0, 200);
        assert!(failed.2.contains(failure) && !failed.2.contains("private diagnostic"));
        assert!(failed.2.contains(&format!(r#"name="photo" value="{key}""#)));
        assert!(failed.2.contains(&format!(r#"<form action="{path}""#)));
        let (sent, mail) = exchange(&accepting, &listener, &path, &data, false).await;
        assert_eq!(sent.0, 303);
        assert_eq!(sent.1[header::LOCATION], format!("/thanks{suffix}"));
        let text = parse_mail(mail.as_bytes())
            .expect("mail")
            .get_body()
            .expect("body");
        assert!(text.starts_with(&format!("Photo enquiry: /{}\r\n", key.replace('.', "#"))));
        assert!(text.contains("--- Visitor message ---\r\nPrint?"));
    }
}

#[tokio::test]
async fn inline_errors_preserve_escaped_fields_without_redirect() {
    let site = app(&Env::empty());
    let reply = post(
        &site,
        FORM,
        "name=%22%3E%3Cimg%3E&email=a%40local&message=%3C%2Ftextarea%3E%3Cscript%3E",
    )
    .await;
    assert_eq!(reply.0, 200);
    assert!(!reply.1.contains_key(header::LOCATION));
    assert!(reply.2.contains("value=\"&quot;&gt;&lt;img&gt;\""));
    assert!(reply.2.contains("&lt;/textarea&gt;&lt;script&gt;"));
    assert!(
        reply
            .2
            .contains("value=\"a@local\" aria-invalid=\"true\" aria-describedby=\"email-error\"")
    );
    assert!(reply.2.contains("<li id=\"email-error\">"));
    assert_eq!(reply.2.matches(" aria-invalid=\"true\"").count(), 1);
    assert!(!reply.2.contains("panel-contact"));
    let empty = post(&site, FORM, "name=+&message=%0A").await;
    for id in ["name", "email", "message"] {
        assert!(
            empty
                .2
                .contains(&format!("aria-describedby=\"{id}-error\""))
        );
        assert!(empty.2.contains(&format!("<li id=\"{id}-error\">")));
    }
}

#[tokio::test]
async fn honeypot_and_validation_precede_shared_limit_and_unconfigured_mail() {
    let mut env = Env::empty();
    env.set("GMAIL_USER", "YourName@GMAIL.COM")
        .set("CONTACT_TO", "inbox@example.org")
        .set("GMAIL_APP_PASSWORD", std::process::id().to_string())
        .set("SMTP_HOST", "127.0.0.1");
    let site = app(&env);
    for _ in 0..6 {
        let bad = r#"{"name":"Sam","email":"a@b.co\r\nBcc:other@example.org","message":"hello"}"#;
        error(
            &post(&site, API, bad).await,
            400,
            "Please fill in every field.",
        );
        assert_eq!(
            post(&site, API, r#"{"company":[]}"#).await.2,
            r#"{"ok":true}"#
        );
        assert_eq!(post(&site, FORM, "company=+").await.0, 303);
    }
    for _ in 0..4 {
        error(
            &post(&site, API, VALID).await,
            503,
            "Messages can't be sent right now. Please try again later.",
        );
    }
    let reply = post(&site, FORM, ENCODED).await;
    assert_eq!(reply.0, 200);
    assert!(reply.2.contains("Messages can't be sent right now."));
    assert!(reply.2.contains("Print?</textarea>"));
    error(&post(&site, API, VALID).await, 429, LIMIT);
    assert!(post(&site, FORM, ENCODED).await.2.contains(LIMIT));
    assert_eq!(
        post(&site, FORM, "company=bot").await.1[header::LOCATION],
        "/thanks"
    );
}

async fn forwarded(site: &Router, peer: &str, real: Option<&str>, chain: &str) -> u16 {
    let mut req = Request::post(API)
        .header("x-forwarded-for", chain)
        .extension(ConnectInfo(peer.parse::<SocketAddr>().expect("socket")));
    if let Some(real) = real {
        req = req.header("x-real-ip", real);
    }
    request(site, req.body(Body::from(VALID)).expect("request"))
        .await
        .0
}

#[tokio::test]
async fn spoofed_prefix_cannot_change_visitor_and_two_visitors_get_two_buckets() {
    let mut env = Env::empty();
    env.set("TRUST_PROXY", "true");
    let site = app(&env);
    for n in 1..=6 {
        let visitor = if n % 2 == 0 {
            "::ffff:192.0.2.1"
        } else {
            "192.0.2.1"
        };
        let chain = format!("203.0.113.{n}, {visitor}, 10.0.0.1");
        assert_eq!(
            forwarded(&site, PEER, None, &chain).await,
            if n == 6 { 429 } else { 503 }
        );
    }
    assert_eq!(
        forwarded(&site, PEER, None, "192.0.2.2, 10.0.0.1").await,
        503
    );
    for n in 1..=6 {
        let invalid = format!("random-{n}, 10.0.0.1");
        assert_eq!(
            forwarded(&site, PEER, None, &invalid).await,
            if n == 6 { 429 } else { 503 }
        );
    }
}

#[tokio::test]
async fn disabled_or_untrusted_peer_cannot_rotate_either_header() {
    for (flag, peer) in [
        ("true", "203.0.113.2:9000"),
        ("false", PEER),
        (" true ", PEER),
    ] {
        let mut env = Env::empty();
        env.set("TRUST_PROXY", flag);
        let site = app(&env);
        for n in 1..=6 {
            let addr = format!("192.0.2.{n}");
            let chain = format!("{addr}, 10.0.0.1");
            assert_eq!(
                forwarded(&site, peer, Some(&addr), &chain).await,
                if n == 6 { 429 } else { 503 }
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_requests_admit_exactly_five() {
    let site = app(&Env::empty());
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..32 {
        let clone = site.clone();
        tasks.spawn(async move { post(&clone, API, VALID).await.0 });
    }
    let mut codes = tasks.join_all().await;
    codes.sort_unstable();
    assert_eq!(&codes[..27], &[429; 27]);
    assert_eq!(&codes[27..], &[503; 5]);
}

async fn smtp(listener: &TcpListener, reject: bool) -> String {
    let (socket, _) = listener.accept().await.expect("accept");
    let mut conn = BufReader::new(socket);
    let mut data = String::new();
    for (reply, expected) in [
        ("220 localhost", "EHLO "),
        ("250-localhost\r\n250 AUTH PLAIN", "AUTH PLAIN "),
        ("235 ok", "MAIL FROM:<sender@example.org>"),
        ("250 ok", "RCPT TO:<inbox@example.org>"),
        ("250 ok", "DATA"),
    ] {
        conn.write_all(format!("{reply}\r\n").as_bytes())
            .await
            .expect("reply");
        let mut line = String::new();
        conn.read_line(&mut line).await.expect("command");
        assert!(line.starts_with(expected), "expected {expected}");
    }
    if reject {
        conn.write_all(b"550 private diagnostic\r\n")
            .await
            .expect("reject");
        return data;
    }
    conn.write_all(b"354 proceed\r\n").await.expect("data");
    loop {
        let mut line = String::new();
        assert_ne!(conn.read_line(&mut line).await.expect("line"), 0);
        if line == ".\r\n" {
            break;
        }
        data.push_str(line.strip_prefix('.').unwrap_or(&line));
    }
    conn.write_all(b"250 accepted\r\n").await.expect("accepted");
    let mut quit = String::new();
    conn.read_line(&mut quit).await.expect("quit");
    assert_eq!(quit, "QUIT\r\n");
    conn.write_all(b"221 bye\r\n").await.expect("bye");
    data
}

fn compare_with_node(data: &str) {
    // Golden captured from mailer.js buildMessage with the same synthetic fields.
    let node = parse_mail(include_bytes!("golden/contact.eml")).expect("Node message");
    let rust = parse_mail(data.as_bytes()).expect("lettre message");
    let keys = |mail: &mailparse::ParsedMail<'_>| {
        let mut keys: Vec<_> = mail
            .headers
            .iter()
            .map(mailparse::MailHeader::get_key)
            .collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&rust), keys(&node));
    for key in ["From", "To", "Reply-To"] {
        let address = |mail: &mailparse::ParsedMail<'_>| {
            addrparse_header(mail.headers.get_first_header(key).expect("header"))
                .expect("addresses")
                .extract_single_info()
                .expect("one address")
        };
        assert_eq!(address(&rust), address(&node));
    }
    for key in ["Subject", "MIME-Version"] {
        assert_eq!(
            rust.headers.get_first_value(key),
            node.headers.get_first_value(key)
        );
    }
    assert_eq!(rust.ctype.mimetype, node.ctype.mimetype);
    assert_eq!(
        rust.ctype.charset.to_lowercase(),
        node.ctype.charset.to_lowercase()
    );
    assert_eq!(
        rust.get_body().expect("body"),
        node.get_body().expect("golden")
    );
}

fn smtp_env(listener: &TcpListener) -> Env {
    let mut env = Env::empty();
    env.set("SITE_NAME", "Café")
        .set("GMAIL_USER", "sender@example.org")
        .set("GMAIL_APP_PASSWORD", std::process::id().to_string())
        .set("CONTACT_TO", "inbox@example.org")
        .set("SMTP_HOST", "127.0.0.1")
        .set(
            "SMTP_PORT",
            listener.local_addr().expect("socket").port().to_string(),
        );
    env
}

#[tokio::test]
async fn default_transport_starts_with_tls_and_fails_closed() {
    use tokio::io::AsyncReadExt as _;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("loopback");
    let site = app(&smtp_env(&listener));
    let probe = async {
        let (mut stream, _) = listener.accept().await.expect("TLS connection");
        let mut bytes = [0; 6];
        stream.read_exact(&mut bytes).await.expect("TLS record");
        assert_eq!(bytes[0], 22); // handshake
        assert_eq!(bytes[5], 1); // ClientHello
        stream
            .write_all(b"220 plaintext server\r\n")
            .await
            .expect("reply");
    };
    let (reply, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(post(&site, API, VALID), probe)
    })
    .await
    .expect("TLS handshake");
    error(
        &reply,
        502,
        "Your message could not be sent. Please try again later.",
    );
}

async fn exchange(
    site: &Router,
    listener: &TcpListener,
    path: &str,
    data: &str,
    reject: bool,
) -> (Reply, String) {
    let round_trip = async { tokio::join!(post(site, path, data), smtp(listener, reject)) };
    tokio::time::timeout(Duration::from_secs(5), round_trip)
        .await
        .expect("SMTP exchange")
}

async fn local_mail() -> (Router, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("loopback");
    let mut env = smtp_env(&listener);
    env.set("SMTP_SECURE", "false");
    (app(&env), listener)
}

async fn enquiry_key(site: &Router) -> String {
    gallery_key(site, "/").await
}

async fn gallery_key(site: &Router, path: &str) -> String {
    let response = site
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).expect("request"))
        .await
        .expect("router");
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    std::str::from_utf8(&bytes)
        .expect("gallery")
        .split_once("href=\"/contact?photo=")
        .expect("enquire")
        .1
        .split_once('"')
        .expect("key")
        .0
        .to_owned()
}

async fn enquiry_page(site: &Router, key: &str) -> String {
    let path = format!("/contact?photo={key}");
    let req = Request::get(path).body(Body::empty()).expect("request");
    let reply = request(site, req).await;
    assert_eq!(reply.0, 200);
    reply.2
}

#[tokio::test]
async fn enquiry_mail_uses_only_a_valid_public_origin() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("view.jpg"), include_bytes!("fixtures/wide.jpeg"))?;
    let urban = root.path().join("photos/urban");
    std::fs::create_dir_all(&urban)?;
    std::fs::write(
        urban.join("city.jpg"),
        include_bytes!("fixtures/square.jpeg"),
    )?;
    for (setting, origin) in [
        (
            Some("https://photos.example:8443"),
            "https://photos.example:8443",
        ),
        (Some("https://photos.example/"), "https://photos.example"),
        (Some("https://photos.example/path"), ""),
        (None, ""),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut env = smtp_env(&listener);
        env.set("SMTP_SECURE", "false")
            .set("GALLERIES", "featured,urban");
        if let Some(url) = setting {
            env.set("PUBLIC_URL", url);
        }
        let (cfg, content) = startup_at(&env, root.path()).expect("config");
        let site = router_with(AppState::new(&cfg, content, 2026)?);
        let key = enquiry_key(&site).await;
        let id = key.strip_prefix("featured.").expect("gallery");
        let form = format!("{ENCODED}&photo={key}&url=https://untrusted.invalid");
        let (_, mail) = exchange(&site, &listener, FORM, &form, false).await;
        let featured =
            format!("Photo enquiry: {origin}/featured#{id}\nFile: images/featured/view.jpg\n\n");
        assert_body(&mail, &format!("{featured}--- Visitor message ---\nPrint?"));
        let other = gallery_key(&site, "/urban").await;
        let other_id = other.strip_prefix("urban.").expect("gallery");
        let shortlist = format!(
            "{ENCODED}&favourite={other}&favourite={key}&url=https://untrusted.invalid&file=forged"
        );
        let (_, combined) = exchange(&site, &listener, FORM, &shortlist, false).await;
        let urban =
            format!("Photo enquiry: {origin}/urban#{other_id}\nFile: images/urban/city.jpg\n\n");
        assert_body(
            &combined,
            &format!("{urban}{featured}--- Visitor message ---\nPrint?"),
        );

        // Pasting the exact second reference into a single-photo enquiry
        // used to produce the same decoded mail as selecting both photos.
        let pasted = form_body(&format!("{featured}Print?"));
        let single = format!("{pasted}&photo={other}");
        let (_, copy) = exchange(&site, &listener, FORM, &single, false).await;
        assert_body(
            &copy,
            &format!("{urban}--- Visitor message ---\n{featured}Print?"),
        );
        let (_, ordinary) = exchange(&site, &listener, FORM, ENCODED, false).await;
        assert_body(&ordinary, "Print?");
    }
    Ok(())
}

#[tokio::test]
async fn enquiry_follows_the_file_and_rejects_a_replacement() -> std::io::Result<()> {
    use std::fs;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut env = smtp_env(&listener);
    env.set("SMTP_SECURE", "false").set("GALLERIES", "featured");
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    let original = dir.join("01-view.jpg");
    let renamed = dir.join("03-hill & sky.jpg");
    fs::write(&original, include_bytes!("fixtures/wide.jpeg"))?;
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let state = AppState::new(&cfg, content, 2026)?;
    let site = router_with(state.clone());
    let refresh = || {
        let (_, content) = startup_at(&env, root.path()).expect("reload");
        state.refresh(&cfg, content, 2026)
    };
    let key = enquiry_key(&site).await;
    let id = key.strip_prefix("featured.").expect("gallery");
    let hidden = format!("name=\"photo\" value=\"{key}\"");
    let page = enquiry_page(&site, &key).await;
    assert!(page.contains(&hidden));
    assert!(page.contains(&format!("class=\"enquiry\" href=\"/featured#{id}\"")));
    assert!(page.contains("src=\"/images/featured/01-view.jpg?"));
    let form = format!("{ENCODED}&photo={key}&url=https://untrusted.invalid&file=fake");
    fs::rename(&original, &renamed)?;
    fs::write(&original, include_bytes!("fixtures/wide.jpeg"))?;
    refresh()?;
    let invalid = post(&site, FORM, &form.replace("name=Sam", "name=")).await;
    assert!(invalid.2.contains(&hidden) && invalid.2.contains("Enter your name."));
    assert!(invalid.2.contains("Photo 2") && invalid.2.contains("Print?</textarea>"));
    let rejected = exchange(&site, &listener, FORM, &form, true).await.0;
    assert!(rejected.2.contains(&hidden) && rejected.2.contains("could not be sent"));
    let (reply, mail) = exchange(&site, &listener, FORM, &form, false).await;
    assert_eq!(reply.0, 303);
    let parsed = parse_mail(mail.as_bytes()).expect("mail");
    assert_eq!(
        parsed.headers.get_first_value("Subject").as_deref(),
        Some("Photo enquiry from Sam via your portfolio")
    );
    let body = parsed.get_body().expect("plain text");
    assert!(body.starts_with(&format!(
        "Photo enquiry: /featured#{id}\r\nFile: images/featured/03-hill%20%26%20sky.jpg\r\n\r\n--- Visitor message ---\r\nPrint?"
    )));
    assert!(!body.contains("untrusted") && !body.contains("fake"));

    // Even an identical visitor-supplied body cannot claim a verified subject.
    let copy = form_body(body.split_once("\r\n\r\n—").expect("signature").0);
    let (_, ordinary) = exchange(&site, &listener, FORM, &copy, false).await;
    let ordinary = parse_mail(ordinary.as_bytes()).expect("ordinary mail");
    assert_eq!(ordinary.get_body().expect("plain text"), body);
    assert_eq!(
        ordinary.headers.get_first_value("Subject").as_deref(),
        Some("New message from Sam via your portfolio")
    );

    // Discovery can still see this file, but the gallery no longer lists it.
    fs::create_dir_all(&cfg.config_dir)?;
    fs::write(cfg.content_json(), r#"{"autoScanFolders":false}"#)?;
    refresh()?;
    assert!(post(&site, FORM, &form).await.2.contains("was not sent"));
    fs::remove_file(cfg.content_json())?;
    refresh()?;
    assert!(enquiry_page(&site, &key).await.contains(&hidden));
    // Replace the file while the old photo is still in the published snapshot.
    let replacement = root.path().join("new.jpg");
    fs::write(&replacement, include_bytes!("fixtures/square.jpeg"))?;
    fs::rename(&replacement, &renamed)?;
    let blocked = tokio::select! {
        reply = post(&site, FORM, &form) => reply,
        _ = listener.accept() => panic!("stale enquiry reached SMTP"),
    };
    assert_eq!(blocked.0, 200);
    assert!(blocked.2.contains("was not sent") && blocked.2.contains("Print?</textarea>"));
    assert!(blocked.2.contains("Send without photo") && !blocked.2.contains(&key));
    assert!(
        enquiry_page(&site, &key)
            .await
            .contains("Send without photo")
    );
    refresh()?;
    let blocked = post(&site, FORM, &form).await;
    assert!(blocked.2.contains("was not sent") && blocked.2.contains("Print?</textarea>"));
    assert!(blocked.2.contains("Send without photo") && !blocked.2.contains(&key));
    assert!(
        enquiry_page(&site, &key)
            .await
            .contains("photo is unavailable")
    );
    fs::remove_file(&renamed)?;
    refresh()?;
    assert!(
        post(&site, FORM, &form)
            .await
            .2
            .contains("photo is unavailable")
    );
    Ok(())
}

#[tokio::test]
async fn favourites_send_together_or_preserve_the_draft() -> std::io::Result<()> {
    use std::fs;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut env = smtp_env(&listener);
    env.set("SMTP_SECURE", "false")
        .set("TYPOGRAPHY", "analog")
        .set("THEME", "ocean")
        .set("GALLERIES", "featured,urban");
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos");
    for gallery in ["featured", "urban"] {
        fs::create_dir_all(dir.join(gallery))?;
        fs::write(
            dir.join(gallery).join("view.jpg"),
            include_bytes!("fixtures/wide.jpeg"),
        )?;
    }
    let (cfg, content) = startup_at(&env, root.path()).expect("config");
    let site = router_with(AppState::new(&cfg, content, 2026)?);
    let first = gallery_key(&site, "/urban").await;
    let second = enquiry_key(&site).await;
    let body = format!("{ENCODED}&favourite={first}&favourite={second}&file=forged");
    for invalid in [
        format!("{body}&photo={first}"),
        format!("{body}&favourite={first}"),
        format!("{body}&favourite="),
        format!("{body}&favourite=..%2Fforged"),
        format!("{body}&favourite={}", "a".repeat(321)),
    ] {
        let result = tokio::select! {
            reply = post(&site, FORM, &invalid) => reply,
            _ = listener.accept() => panic!("invalid selection reached SMTP"),
        };
        assert!(result.2.contains("was not sent") && result.2.contains("Print?</textarea>"));
        assert!(!result.2.contains("forged"));
    }
    let rejected = exchange(&site, &listener, FORM, &body, true).await.0;
    assert_eq!(rejected.2.matches("name=\"favourite\"").count(), 2);
    assert!(rejected.2.contains("--font: 'IBM Plex Mono',"));
    assert!(rejected.2.contains("--accent: #a8ddff;"));
    assert!(!rejected.2.contains("<script>"));
    assert!(rejected.2.contains("Print?</textarea>") && rejected.2.contains("could not be sent"));
    let (reply, mail) = exchange(&site, &listener, FORM, &body, false).await;
    assert_eq!(reply.0, 303);
    let parsed = parse_mail(mail.as_bytes()).expect("mail");
    assert_eq!(
        parsed.headers.get_first_value("Subject").as_deref(),
        Some("Photo enquiry from Sam via your portfolio")
    );
    let text = parsed.get_body().expect("plain text");
    assert!(text.starts_with(&format!(
        "Photo enquiry: /{}\r\nFile: images/urban/view.jpg\r\n\r\nPhoto enquiry: /{}\r\nFile: images/featured/view.jpg\r\n\r\n--- Visitor message ---\r\nPrint?",
        first.replace('.', "#"),
        second.replace('.', "#")
    )));
    assert!(!text.contains("forged"));

    // The last original changed before the watcher published a new snapshot.
    fs::write(
        dir.join("featured/view.jpg"),
        include_bytes!("fixtures/square.jpeg"),
    )?;
    let result = tokio::select! {
        reply = post(&site, FORM, &body) => reply,
        _ = listener.accept() => panic!("partially stale selection reached SMTP"),
    };
    assert!(
        result
            .2
            .contains(r#"<p class="errors" role="alert">Some favourites are unavailable"#)
    );
    assert!(result.2.contains("Print?</textarea>") && result.2.contains("Send with listed photos"));
    assert!(result.2.contains(&first) && !result.2.contains(&second));
    assert_eq!(result.2.matches("name=\"favourite\"").count(), 1);
    Ok(())
}

#[tokio::test]
async fn invalid_references_never_send_or_consume_quota_and_json_ignores_photo() {
    let (site, listener) = local_mail().await;
    let key = enquiry_key(&site).await;
    for bad in [
        "",
        "https://untrusted.invalid",
        "..%2Fimages%2Fprivate.jpg",
        "featured.shot-1",
        &format!("absent.{key}"),
        &format!("{key}%0D%0ABcc:other@example.org"),
        &format!("{key}&%70hoto={key}"),
    ] {
        let reply = post(&site, FORM, &format!("{ENCODED}&photo={bad}")).await;
        for html in [reply.2, enquiry_page(&site, bad).await] {
            assert!(html.contains("photo is unavailable"));
            assert!(!html.contains("name=\"photo\"") && !html.contains("untrusted.invalid"));
        }
    }
    let data = json!({"name":"Sam","email":"visitor@example.org","message":"Print?","photo":key,"favourite":[key]});
    let (_, mail) = exchange(&site, &listener, API, &data.to_string(), false).await;
    assert_body(&mail, "Print?");
    let ordinary = parse_mail(mail.as_bytes()).expect("JSON mail");
    assert_eq!(
        ordinary.headers.get_first_value("Subject").as_deref(),
        Some("New message from Sam via your portfolio")
    );
}

#[tokio::test]
async fn photo_forms_share_the_limit_and_preserve_context_when_mail_is_off() {
    let site = app(&Env::empty());
    let key = enquiry_key(&site).await;
    let form = format!("{ENCODED}&photo={key}");
    let hidden = format!("name=\"photo\" value=\"{key}\"");
    let head = Request::head(format!("/contact?photo={key}"))
        .body(Body::empty())
        .expect("request");
    let reply = request(&site, head).await;
    assert_eq!(reply.0, 200);
    assert_eq!(reply.2, "");
    let page = enquiry_page(&site, &key).await;
    assert_eq!(reply.1[header::CONTENT_LENGTH], page.len().to_string());
    assert_eq!(post(&site, FORM, "photo=bad&company=bot").await.0, 303);
    let reply = post(&site, FORM, &form).await;
    assert!(reply.2.contains(&hidden) && reply.2.contains("can't be sent"));
    let saved = format!("{ENCODED}&favourite={key}");
    let reply = post(&site, FORM, &saved).await;
    assert!(reply.2.contains(&key) && reply.2.contains("can't be sent"));
    for _ in 0..3 {
        assert_eq!(post(&site, API, VALID).await.0, 503);
    }
    let reply = post(&site, FORM, &saved).await;
    assert!(reply.2.contains(&key) && reply.2.contains(LIMIT));
    let reply = post(&site, FORM, &form).await;
    assert!(reply.2.contains(&hidden) && reply.2.contains(LIMIT));
}

fn form_body(message: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("name", "Sam")
        .append_pair("email", "visitor@example.org")
        .append_pair("message", message)
        .finish()
}

fn assert_body(mail: &str, message: &str) {
    let body = parse_mail(mail.as_bytes())
        .expect("mail")
        .get_body()
        .expect("decoded body");
    let expected = format!(
        "{message}\n\n— Sam\nvisitor@example.org\n\nSent from the contact form on Café's portfolio. Reply to this email to answer Sam directly."
    );
    assert!(
        body == expected.replace('\n', "\r\n"),
        "decoded SMTP body differs from submitted text"
    );
}

#[tokio::test]
async fn multibyte_form_survives_refill_and_delivery() {
    let (site, listener) = local_mail().await;
    let message = "日".repeat(2300);
    let form = form_body(&message);
    assert!(form.len() > 20_000);
    let invalid = post(&site, FORM, &form.replace("name=Sam", "name=")).await;
    assert_eq!(invalid.0, 200);
    assert!(invalid.2.contains(&format!("{message}</textarea>")));
    let (reply, mail) = exchange(&site, &listener, FORM, &form, false).await;
    assert_eq!(reply.0, 303);
    assert_body(&mail, &message);
}

#[tokio::test]
async fn native_line_endings_count_once_but_json_still_counts_crlf_twice() {
    let (site, listener) = local_mail().await;
    let text = format!("first\nsecond\n{}END", "x".repeat(4984));
    assert_eq!(text.encode_utf16().count(), 5000);
    let form = form_body(&text.replace('\n', "\r\n"));
    let (reply, mail) = exchange(&site, &listener, FORM, &form, false).await;
    assert_eq!(reply.0, 303);
    assert_body(&mail, &text);

    let mixed = form_body("first\r\nsecond\rlast");
    let invalid = post(&site, FORM, &mixed.replace("name=Sam", "name=")).await;
    assert!(invalid.2.contains("first\nsecond\nlast</textarea>"));

    let mut data: serde_json::Value = serde_json::from_str(VALID).expect("valid JSON");
    data["message"] = json!(text.replace('\n', "\r\n"));
    let (reply, mail) = exchange(&site, &listener, API, &data.to_string(), false).await;
    assert_eq!(reply.0, 200);
    assert_body(&mail, text.strip_suffix("ND").expect("two extra CRs"));
}

#[tokio::test]
async fn unparseable_reply_address_preserves_all_five_attempts() {
    let (site, listener) = local_mail().await;
    let email = "sam..lee";
    let invalid = post(&site, FORM, &ENCODED.replace("visitor", email)).await;
    assert_eq!(invalid.0, 200);
    assert!(invalid.2.contains(
        "value=\"sam..lee@example.org\" aria-invalid=\"true\" aria-describedby=\"email-error\""
    ));
    error(
        &post(&site, API, &VALID.replace("visitor", email)).await,
        400,
        "Please fill in every field.",
    );
    for _ in 0..5 {
        let (reply, _) = exchange(&site, &listener, API, VALID, false).await;
        assert_eq!(reply.0, 200);
    }
    error(&post(&site, API, VALID).await, 429, LIMIT);
}

#[tokio::test]
async fn smtp_delivery_and_refusal_through_both_routes() {
    let (site, listener) = local_mail().await;
    let sent =
        json!({"name":" Zoë, 李 ","email":"visitor@example.org","message":"Hello\n.\nA print?"})
            .to_string();
    let form = "name=Zo%C3%AB%2C+%E6%9D%8E&email=visitor%40example.org&message=Hello%0D%0A.%0D%0AA+print%3F";
    let exchange =
        async |path: &str, data: &str, reject| exchange(&site, &listener, path, data, reject).await;
    let (reply, mail) = exchange(API, &sent, false).await;
    assert_eq!(reply.0, 200);
    assert_eq!(reply.2, r#"{"ok":true}"#);
    compare_with_node(&mail);
    let (reply, mail) = exchange(FORM, form, false).await;
    assert_eq!(reply.0, 303);
    assert_eq!(reply.1[header::LOCATION], "/thanks");
    compare_with_node(&mail);
    let failure = "Your message could not be sent. Please try again later.";
    error(&exchange(API, VALID, true).await.0, 502, failure);
    let (reply, _) = exchange(FORM, ENCODED, true).await;
    assert_eq!(reply.0, 200);
    assert!(reply.2.contains(failure) && !reply.2.contains("private diagnostic"));
    let injected = json!({"name":"Sam\r\nBcc: other@example.org","email":"visitor@example.org","message":"Hello"});
    let (_, mail) = exchange(API, &injected.to_string(), false).await;
    let parsed = parse_mail(mail.as_bytes()).expect("mail");
    assert!(parsed.headers.get_first_header("Bcc").is_none());
    assert_eq!(
        parsed.headers.get_first_value("Subject").as_deref(),
        Some("New message from Sam Bcc: other@example.org via your portfolio")
    );
}
