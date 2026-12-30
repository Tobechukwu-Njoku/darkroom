//! Permit only the two bundled viewer scripts and declarative speculation rules.
//!
//! The markup is parsed by `html5ever` (a dev-dependency only), the same tree builder Servo uses, so the
//! check sees the document a browser builds: insertion modes, raw-text elements (`<style>`, `<textarea>`,
//! `<title>`) and foreign content (SVG, `MathML`) are all handled by the real algorithm. A plain tokeniser
//! cannot do this. Run without tree-builder state an `<!--` inside a stylesheet opens a comment that
//! swallows the `<script>` after it, and conversely a legitimate `content: "<script>"` CSS rule looks like
//! a tag — one false pass and one false failure, on markup §6.1 puts on every page from PR 3 onward.
//!
//! The rules, all from the parsed tree:
//!
//! - One copy at most of each bundled viewer script, byte for byte and without attributes.
//! - At most one HTML script with only `type="speculationrules"` and a JSON object body.
//! - `<iframe>`, `<frame>`, `<object>`, `<embed>`, `<applet>` — each can load a document that runs script.
//! - Any `on…` attribute.
//! - Any attribute whose decoded value is a `javascript:` or `vbscript:` URL, after stripping the characters
//!   browsers ignore in a URL scheme. Free-text attributes (`alt`, `title`, …) are exempt, since captions are
//!   user-supplied prose; `<meta content>` is checked anywhere in the value, for `refresh` redirects.
//! - Constructs no template will ever emit are violations in their own right, so CI fails loudly instead of
//!   analysing markup whose parse depends on state the check does not model: `<frameset>`, `<frame>`,
//!   `<noscript>`, and any `shadowrootmode` attribute (a declarative shadow root, whose children the parser
//!   moves into a tree of its own).
//!
//! **The spelling of the opener is deliberately not checked.** Two earlier rounds compared counts of the
//! literal `<script type="speculationrules">` in the raw bytes against the tree, because the source has no
//! spans; each round produced a fresh bypass, the last one by balancing the counts with the literal in an
//! unrelated attribute and an entity-encoded mention in a paragraph. The requirement was self-imposed — §7
//! asks for one Speculation Rules block, and `<script type='speculationrules'>` is the same block — so the
//! element itself is checked instead and the counting is gone. The one thing counting could still have caught
//! is a script the parser does not leave in the finished tree; `<frameset>` is the only construct in the
//! insertion-mode rules that removes an inserted element, and it is rejected outright.
//!
//! `<template>` contents hang off the element rather than being children, and are walked explicitly.
//!
//! Input must be valid UTF-8: the server emits nothing else, and a browser honours a UTF-16 BOM where a
//! lossy decode would turn an empty classic script into unreadable text. Anything else is an error, not
//! "clean", so the fixture that must fail may fail either way.

use std::path::{Path, PathBuf};

use axum::{body::Body, http::Request};
use html5ever::{
    Attribute, ParseOpts, QualName, parse_document, tendril::TendrilSink,
    tree_builder::TreeBuilderOpts,
};
use http_body_util::BodyExt;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use tower::ServiceExt;

const ALLOWED_SCRIPT_TYPE: &str = "speculationrules";
const FRAME_TAGS: &[&str] = &["iframe", "frame", "object", "embed", "applet"];
/// Never emitted by any template, and each one is parsed by rules this check does not model, so it is a
/// violation in its own right rather than something to analyse. `<frameset>` discards the body it follows,
/// taking any `<script>` in it out of the finished tree although the browser prepared that script at its
/// closing tag; `<frame>` loads a document of its own; and `<noscript>` parses *differently depending on
/// whether scripting is enabled*, in both directions — with scripting on, `<!--` inside it is raw text, so
/// `</noscript>` closes the element and what follows is live markup, and with scripting off the same bytes
/// are a comment. Neither reading is uniformly stricter, so it is simply refused.
const NEVER_SERVED_TAGS: &[&str] = &["frameset", "frame", "noscript"];
const FREE_TEXT_ATTRS: &[&str] = &[
    "alt",
    "title",
    "aria-label",
    "aria-description",
    "aria-roledescription",
    "placeholder",
    "label",
    "value",
];

#[derive(Default)]
struct Scripts {
    rules: usize,
    viewer: usize,
    favourites: usize,
}

const FAVOURITES: &str = include_str!("../assets/favourites.js");
const VIEWER: &str = include_str!("../assets/viewer.js");

/// Every violation in `src`, empty when it is clean.
fn violations(src: &str) -> Vec<String> {
    // `scripting_enabled` governs nothing else in the tree builder: it only decides whether `<noscript>`
    // content is raw text or markup, and a `<noscript>` is a violation either way now. Left at `false`, the
    // reading a browser with script off uses, because it keeps the element's children in the tree and so
    // reports what is inside as well as the element itself.
    let opts = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: false,
            ..TreeBuilderOpts::default()
        },
        ..ParseOpts::default()
    };
    let dom = parse_document(RcDom::default(), opts).one(src);
    let mut found = Vec::new();
    let mut scripts = Scripts::default();
    walk(&dom.document, &mut found, &mut scripts);

    if scripts.rules > 1 || scripts.viewer > 1 || scripts.favourites > 1 {
        found.push("duplicate script block".into());
    }
    found
}

#[test]
fn favourites_exception_is_exact_and_unique() {
    let source = FAVOURITES;
    let script = format!("<script>{source}</script>");
    assert_eq!(violations(&script), Vec::<String>::new());
    for invalid in [
        script.repeat(2),
        format!("<script>{source}alert(1)</script>"),
        format!("<script src=/other>{source}</script>"),
        format!("<svg>{script}</svg>"),
    ] {
        assert_ne!(violations(&invalid), Vec::<String>::new());
    }
}

/// Why this `script` element is not the one allowed Speculation Rules block, or `None` when it is.
fn script_violation(node: &Handle, name: &QualName, attrs: &[Attribute]) -> Option<String> {
    if name.ns != html5ever::ns!(html) {
        return Some(format!("<script> in {}", ns_label(&name.ns)));
    }
    let [attr] = attrs else {
        return Some(format!(
            "<script> with {} attributes, the only one allowed is `type`",
            attrs.len()
        ));
    };
    if &*attr.name.local != "type" || !attr.value.eq_ignore_ascii_case(ALLOWED_SCRIPT_TYPE) {
        return Some(format!(
            "<script {}=\"{}\">, the only one allowed is type=\"{ALLOWED_SCRIPT_TYPE}\"",
            attr.name.local, attr.value
        ));
    }
    // §7's block is JSON. A classic script would be rejected by the type above, so this is about the body
    // being what it claims: a speculation-rules block whose JSON does not parse is silently ignored by the
    // browser, which is a prerendering regression CI should catch.
    let body = text_of(node);
    if serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&body).is_err() {
        return Some(format!(
            "<script type=\"{ALLOWED_SCRIPT_TYPE}\"> body is not a JSON object: {body:?}"
        ));
    }
    None
}

/// The text directly inside an element.
fn text_of(node: &Handle) -> String {
    node.children
        .borrow()
        .iter()
        .filter_map(|child| match &child.data {
            NodeData::Text { contents } => Some(contents.borrow().to_string()),
            _ => None,
        })
        .collect()
}

/// One node of the parsed tree and its descendants, including a `<template>`'s contents.
fn walk(node: &Handle, found: &mut Vec<String>, scripts: &mut Scripts) {
    if let NodeData::Element {
        name,
        attrs,
        template_contents,
        ..
    } = &node.data
    {
        let local: &str = &name.local;
        let attrs = attrs.borrow();

        if local == "script" {
            if name.ns == html5ever::ns!(html) && attrs.is_empty() {
                match text_of(node).as_str() {
                    VIEWER => scripts.viewer += 1,
                    FAVOURITES => scripts.favourites += 1,
                    _ => found.push("unexpected inline script".into()),
                }
            } else if let Some(why) = script_violation(node, name, &attrs) {
                found.push(why);
            } else {
                scripts.rules += 1;
            }
        }
        if FRAME_TAGS.contains(&local) {
            found.push(format!("<{local}> can load script"));
        }
        if NEVER_SERVED_TAGS.contains(&local) {
            found.push(format!(
                "<{local}> is never served and changes how the rest parses"
            ));
        }

        for attr in attrs.iter() {
            let key: &str = &attr.name.local;
            let value: &str = &attr.value;
            if key.len() > 2 && key.starts_with("on") {
                found.push(format!("event handler {key} on <{local}>"));
            }
            // A declarative shadow root: its children are a separate tree the parser attaches elsewhere, and
            // we never serve one. Rejected outright rather than analysed.
            if key == "shadowrootmode" {
                found.push(format!("declarative shadow root on <{local}>"));
            }
            if FREE_TEXT_ATTRS.contains(&key) {
                continue;
            }
            let url = scheme_view(value);
            let script_url = url.starts_with("javascript:") || url.starts_with("vbscript:");
            let in_meta = local == "meta" && key == "content" && url.contains("javascript:");
            if script_url || in_meta {
                found.push(format!("script URL in {key} on <{local}>: {value}"));
            }
        }

        // `template_contents` hangs off the element instead of being a child, so an unwalked `<template>` is
        // a blind spot. Its contents are inert without script and we emit no `<template>`, but walking them
        // costs one line.
        if let Some(contents) = template_contents.borrow().as_ref() {
            walk(contents, found, scripts);
        }
    }

    for child in node.children.borrow().iter() {
        walk(child, found, scripts);
    }
}

#[test]
fn only_one_exact_inline_viewer_script_is_allowed_alongside_the_rules() {
    let viewer = format!("<script>{VIEWER}</script>");
    let rules = r#"<script type="speculationrules">{}</script>"#;
    let found = violations(&format!("{rules}{viewer}"));
    assert!(found.is_empty(), "{found:?}");
    for invalid in [
        format!("{rules}{rules}"),
        format!("{viewer}{viewer}"),
        format!("<script>{VIEWER} </script>"),
        format!("<script src='/other'>{VIEWER}</script>"),
        format!("<svg>{viewer}</svg>"),
    ] {
        assert!(!violations(&invalid).is_empty(), "accepted altered script");
    }
}

fn ns_label(ns: &html5ever::Namespace) -> &'static str {
    match *ns {
        ref n if *n == html5ever::ns!(svg) => "SVG content",
        ref n if *n == html5ever::ns!(mathml) => "MathML content",
        _ => "HTML content",
    }
}

/// The value as a URL parser sees its scheme: leading C0 controls and spaces trimmed, tab and newline
/// removed anywhere, lower-cased.
fn scheme_view(value: &str) -> String {
    value
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Violations in these bytes; anything that is not valid UTF-8 is an error, never "clean".
fn check_bytes(what: &str, bytes: &[u8]) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{what}: not valid UTF-8: {e}"))?;
    Ok(violations(text))
}

/// Violations in one file; unreadable input is an error, never "clean".
fn check_file(path: &Path) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    check_bytes(&path.display().to_string(), &bytes)
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("directory entry").path())
        .collect();
    files.sort();
    assert!(!files.is_empty(), "{} is empty", dir.display());
    files
}

fn fixtures(kind: &str) -> Vec<PathBuf> {
    files_in(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("ci/no-script-fixtures")
            .join(kind),
    )
}

#[test]
fn clean_fixtures_pass() {
    for path in fixtures("pass") {
        let found = check_file(&path).expect("readable fixture");
        assert!(
            found.is_empty(),
            "{} should pass: {found:?}",
            path.display()
        );
    }
}

#[test]
fn dirty_fixtures_fail() {
    for path in fixtures("fail") {
        // Rejected either way: violations, or input the server would never emit (not UTF-8).
        let rejected = match check_file(&path) {
            Ok(found) => !found.is_empty(),
            Err(_) => true,
        };
        assert!(rejected, "{} should fail", path.display());
    }
}

#[test]
fn unreadable_input_is_an_error() {
    assert!(check_file(Path::new("ci/no-script-fixtures/does-not-exist.html")).is_err());
    assert!(check_file(Path::new(env!("CARGO_MANIFEST_DIR"))).is_err());
}

/// The paths in `ci/served-paths.txt`, comments and blank lines skipped. A last line without a newline counts.
fn served_paths() -> Vec<String> {
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("ci/served-paths.txt");
    let text = std::fs::read_to_string(&list).expect("ci/served-paths.txt");
    let paths: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect();
    assert!(!paths.is_empty(), "ci/served-paths.txt lists no paths");
    paths
}

/// Every listed path, through the router without a socket: must answer 2xx and be clean.
#[tokio::test]
async fn served_paths_are_script_free() {
    let state = darkroom::default_state();
    let paths = state.text_paths();
    let mut listed = served_paths();
    listed.sort();
    assert_eq!(
        listed, paths,
        "CI inventory must match every served text resource"
    );
    check_inventory(state, paths).await;
}

async fn check_inventory(state: darkroom::AppState, paths: Vec<String>) {
    let app = darkroom::router_with(state);
    for path in paths {
        let res = app
            .clone()
            .oneshot(Request::get(&path).body(Body::empty()).expect("request"))
            .await
            .expect("infallible");
        assert!(
            res.status().is_success(),
            "{path} answered {}",
            res.status()
        );
        let body = res.into_body().collect().await.expect("body").to_bytes();
        let found = check_bytes(&path, &body).expect("UTF-8 response");
        assert!(found.is_empty(), "{path}: {found:?}");
    }
}

/// CI only: scans the responses the release binary served over a real socket, saved to `$NO_SCRIPT_DIR`.
#[test]
#[ignore = "needs NO_SCRIPT_DIR; run by CI after fetching every served path"]
fn saved_responses_are_script_free() {
    let dir = std::env::var_os("NO_SCRIPT_DIR").expect("NO_SCRIPT_DIR must be set");
    let files = files_in(Path::new(&dir));
    assert_eq!(
        files.len(),
        served_paths().len(),
        "one saved response per served path"
    );
    let mut failures = Vec::new();
    for path in files {
        match check_file(&path) {
            Ok(found) if found.is_empty() => {}
            Ok(found) => failures.push(format!("{}: {found:?}", path.display())),
            Err(e) => failures.push(e),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[tokio::test]
async fn discovered_names_are_data_in_the_gallery_and_directory_inventory() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    std::fs::create_dir_all(&dir)?;
    let filename = "javascript:alert(1)<script>\"><img onerror=x>.jpg";
    std::fs::write(dir.join(filename), include_bytes!("fixtures/wide.jpeg"))?;
    std::fs::create_dir(root.path().join("config"))?;
    std::fs::write(
        root.path().join("config/content.json"),
        serde_json::to_vec(&serde_json::json!({"translations":{"it":{
            "name":"</title><script>alert(1)</script>",
            "about":{"bio":"<iframe>"},
            "galleries":{"featured":{
                "title":"</h1><script>alert(2)</script>",
                "photos":{(filename):{
                    "caption":"<script>alert(3)</script>",
                    "description":"javascript:alert(4)",
                    "alt":"\" onerror=\"alert(5)"
                }}
            }}
        }}}))?,
    )?;
    std::fs::write(
        root.path().join("config/appearance.json"),
        serde_json::to_vec(&serde_json::json!({"galleries":[
            {"id":"featured","cover":filename,"focalPoints":{(filename):[14,86]}}
        ]}))?,
    )?;
    let mut env = darkroom::jsenv::Env::empty();
    env.set("PUBLIC_URL", "https://photos.example")
        .set("MULTILINGUAL", "true")
        .set("HOME_PAGE", "covers")
        .set("GALLERY_FEATURED_TAGLINE", "java\tscript:alert(1)")
        .set("SITE_NAME", "</title><script>alert(1)</script>");
    let (cfg, content) = darkroom::startup_at(&env, root.path()).expect("config");
    let state = darkroom::AppState::new(&cfg, content, 2026)?;
    let mut paths = state.text_paths();
    assert!(paths.contains(&"/images/featured/".to_owned()));
    assert!(paths.contains(&"/sitemap.xml".to_owned()));
    assert!(paths.contains(&"/robots.txt".to_owned()));
    for code in ["fr", "es", "de", "it"] {
        assert!(paths.contains(&format!("/featured?lang={code}")));
    }
    let page = darkroom::router_with(state.clone())
        .oneshot(
            Request::get("/featured")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("router");
    let html = page.into_body().collect().await.expect("body").to_bytes();
    let link = std::str::from_utf8(&html)
        .expect("gallery")
        .split_once("class=\"enquire\" href=\"")
        .expect("enquire")
        .1
        .split_once('"')
        .expect("photo reference")
        .0;
    paths.push(link.to_owned());
    let key = link.strip_prefix("/contact?photo=").expect("published key");
    for suffix in ["", "?lang=fr", "?lang=es", "?lang=de", "?lang=it"] {
        paths.push(format!("/photo/{key}{suffix}"));
    }
    paths.push(format!("{link}&lang=it"));
    check_inventory(state, paths).await;
    Ok(())
}

#[tokio::test]
async fn contact_error_redisplay_keeps_submitted_markup_inert() {
    let payload = "name=%22%3E%3Cimg+onerror%3Dx%3E&email=bad&message=%3C%2Ftextarea%3E%3Cscript%3Ex%3C%2Fscript%3E";
    let request = Request::post("/contact")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(payload))
        .expect("form");
    let response = darkroom::router().oneshot(request).await.expect("router");
    assert_eq!(response.status(), 200);
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let found = check_bytes("/contact", &body).expect("UTF-8 response");
    assert!(found.is_empty(), "{found:?}");
}
