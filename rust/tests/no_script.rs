//! The zero-JavaScript guarantee: nothing the server sends may contain script a browser would run.
//!
//! The markup is parsed by `html5ever` (a dev-dependency only), the same tree builder Servo uses, so the
//! check sees the document a browser builds: insertion modes, raw-text elements (`<style>`, `<textarea>`,
//! `<title>`) and foreign content (SVG, `MathML`) are all handled by the real algorithm. A plain tokeniser
//! cannot do this. Run without tree-builder state an `<!--` inside a stylesheet opens a comment that
//! swallows the `<script>` after it, and conversely a legitimate `content: "<script>"` CSS rule looks like
//! a tag — one false pass and one false failure, on markup §6.1 puts on every page from PR 3 onward.
//!
//! The check has two halves, because `html5ever` does not hand back source spans:
//!
//! 1. **Structure**, from the parsed tree — what a browser would actually run:
//!    - a `script` element anywhere, in HTML *or* in foreign content, unless it is the one allowed
//!      speculation-rules block (§7): HTML namespace, exactly one attribute, `type="speculationrules"`;
//!    - `<iframe>`, `<frame>`, `<object>`, `<embed>`, `<applet>` — each can load a document that runs script;
//!    - any `on…` attribute;
//!    - any attribute whose decoded value is a `javascript:` or `vbscript:` URL, after stripping the
//!      characters browsers ignore in a URL scheme. Free-text attributes (`alt`, `title`, …) are exempt,
//!      since captions are user-supplied prose; `<meta content>` is checked anywhere in the value, for
//!      `refresh` redirects.
//! 2. **The exact opener**, from the raw source: the literal string `<script type="speculationrules">`
//!    must occur exactly as many times as the tree has script elements, and the tree may hold at most one.
//!    That keeps the character-for-character requirement without spans: any other spelling of the opener
//!    (single quotes, extra space, an added attribute, different case) leaves a script element in the tree
//!    with no matching literal, and anything the parser normalised away is caught the same way. Markup that
//!    only *mentions* `<script` in text or CSS builds no script element, so both counts stay zero and it
//!    passes. A document that spells the allowed opener inside text without creating an element is the one
//!    strict-side false positive, and is not markup we emit.
//!
//! Input must be valid UTF-8: the server emits nothing else, and a browser honours a UTF-16 BOM where a
//! lossy decode would turn an empty classic script into unreadable text. Anything else is an error, not
//! "clean", so the fixture that must fail may fail either way.

use std::path::{Path, PathBuf};

use axum::{body::Body, http::Request};
use html5ever::{ParseOpts, parse_document, tendril::TendrilSink};
use http_body_util::BodyExt;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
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
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(src);
    let mut found = Vec::new();
    let mut scripts = 0_usize;
    walk(&dom.document, &mut found, &mut scripts);

    if scripts > 1 {
        found.push(format!("{scripts} script elements, at most one is allowed"));
    }
    let openers = src.matches(ALLOWED_SCRIPT).count();
    if openers != scripts {
        found.push(format!(
            "{scripts} script element(s) in the tree but {openers} literal `{ALLOWED_SCRIPT}` in the source"
        ));
    }
    found
}

/// One element of the parsed tree and its descendants.
fn walk(node: &Handle, found: &mut Vec<String>, scripts: &mut usize) {
    if let NodeData::Element { name, attrs, .. } = &node.data {
        let local: &str = &name.local;
        let attrs = attrs.borrow();

        if local == "script" {
            *scripts += 1;
            let allowed = name.ns == html5ever::ns!(html)
                && attrs.len() == 1
                && &*attrs[0].name.local == "type"
                && &*attrs[0].value == "speculationrules";
            if !allowed {
                found.push(format!("disallowed <script> in {}", ns_label(&name.ns)));
            }
        }
        if FRAME_TAGS.contains(&local) {
            found.push(format!("<{local}> can load script"));
        }

        for attr in attrs.iter() {
            let key: &str = &attr.name.local;
            let value: &str = &attr.value;
            if key.len() > 2 && key.starts_with("on") {
                found.push(format!("event handler {key} on <{local}>"));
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
    }

    for child in node.children.borrow().iter() {
        walk(child, found, scripts);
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
