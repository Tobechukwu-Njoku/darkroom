//! The zero-JavaScript guarantee: nothing the server sends may contain script a browser would run.
//!
//! The markup is run through a WHATWG tokeniser (`html5gum`, a dev-dependency only), so tags that span lines,
//! quoted `>` characters, entity-encoded URLs and duplicate attributes are read the way a browser reads them,
//! and text that merely mentions JavaScript is not a match. The rules, per start tag:
//!
//! - `<script>`: allowed only when its source text is exactly `<script type="speculationrules">` (§7).
//! - `<iframe>`, `<frame>`, `<object>`, `<embed>`, `<applet>`: never — each can load a document that runs script.
//! - Any `on…` attribute: never.
//! - Any attribute whose decoded value is a `javascript:` or `vbscript:` URL, after stripping the characters
//!   browsers ignore in a URL scheme. Free-text attributes (`alt`, `title`, …) are exempt, since captions are
//!   user-supplied prose; `<meta content>` is checked anywhere in the value, for `refresh` redirects.
//!
//! The tokeniser runs **without** tree-builder state switching, so `<style>`, `<textarea>` and similar raw-text
//! content is tokenised as markup too. That is stricter than a browser in HTML content and matches it in SVG
//! foreign content, where `<style>` is not raw text and an `<img onerror>` inside it does run.

use std::path::{Path, PathBuf};

use axum::{body::Body, http::Request};
use html5gum::{DefaultEmitter, Token, Tokenizer};
use http_body_util::BodyExt;
use tower::ServiceExt;

const ALLOWED_SCRIPT: &str = r#"<script type="speculationrules">"#;
const FRAME_TAGS: &[&str] = &["iframe", "frame", "object", "embed", "applet"];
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

/// Every reason `src` would run script, empty when it is clean.
fn violations(src: &str) -> Vec<String> {
    let mut found = Vec::new();
    let tokens = Tokenizer::new_with_emitter(src, DefaultEmitter::<usize>::new_with_span());
    for token in tokens {
        let Ok(Token::StartTag(tag)) = token else {
            continue;
        };
        let name = String::from_utf8_lossy(&tag.name).into_owned();
        let source = src.get(tag.span.start..tag.span.end).unwrap_or("");
        if name == "script" && source != ALLOWED_SCRIPT {
            found.push(format!("disallowed script tag: {source}"));
        }
        if FRAME_TAGS.contains(&name.as_str()) {
            found.push(format!("<{name}> can load script: {source}"));
        }
        for (attr, value) in &tag.attributes {
            let attr = String::from_utf8_lossy(attr);
            let value = String::from_utf8_lossy(value);
            if attr.len() > 2 && attr.starts_with("on") {
                found.push(format!("event handler {attr} on <{name}>"));
            }
            if FREE_TEXT_ATTRS.contains(&attr.as_ref()) {
                continue;
            }
            let url = scheme_view(&value);
            let script_url = |s: &str| s.starts_with("javascript:") || s.starts_with("vbscript:");
            let in_meta = name == "meta" && attr == "content" && url.contains("javascript:");
            if script_url(&url) || in_meta {
                found.push(format!("script URL in {attr} on <{name}>: {value}"));
            }
        }
    }
    found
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

/// Violations in one file; unreadable input is an error, never "clean".
fn check_file(path: &Path) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(violations(&String::from_utf8_lossy(&bytes)))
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
        let found = check_file(&path).expect("readable fixture");
        assert!(!found.is_empty(), "{} should fail", path.display());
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
    for path in served_paths() {
        let res = darkroom::router()
            .oneshot(Request::get(&path).body(Body::empty()).expect("request"))
            .await
            .expect("infallible");
        assert!(
            res.status().is_success(),
            "{path} answered {}",
            res.status()
        );
        let body = res.into_body().collect().await.expect("body").to_bytes();
        let found = violations(&String::from_utf8_lossy(&body));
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
