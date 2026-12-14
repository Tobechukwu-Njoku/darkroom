//! Checklist items 13 and 16, at the level they are claimed at: the real binary and a real
//! listener, not a function call.
//!
//! - 16: `$CONFIG_DIR/content.json` overrides the generated model; a malformed one **fails loudly
//!   at startup** rather than warning or falling back; a leftover `$CONFIG_DIR/content.js` emits
//!   exactly **one** `WARN` and is otherwise ignored.
//! - 13: `GALLERIES` naming nothing that exists no longer yields an empty `categories`.
//!
//! The binary is invoked as `darkroom content-js`, which resolves the configuration exactly as
//! serving does and then prints the model, and once as a server so the route is covered too.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Run {
    fn model(&self) -> Value {
        let body = self
            .stdout
            .strip_prefix("window.PORTFOLIO = ")
            .and_then(|s| s.strip_suffix(";\n"))
            .unwrap_or_else(|| panic!("unexpected body: {:?}", self.stdout));
        serde_json::from_str(body).expect("the model is JSON")
    }

    fn warnings(&self) -> Vec<&str> {
        self.stderr
            .lines()
            .filter(|l| l.contains(" WARN"))
            .collect()
    }
}

/// Runs `darkroom content-js` with a fixed environment and nothing inherited, so a variable set on
/// the machine running the tests cannot change the result.
fn run(config_dir: &Path, vars: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_darkroom"));
    cmd.arg("content-js")
        .env_clear()
        .env("CONFIG_DIR", config_dir)
        .env("PHOTOS_DIR", config_dir.join("no-photos"))
        // Colourless output, so `WARN` can be counted.
        .env("NO_COLOR", "1")
        .current_dir(config_dir);
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("the binary runs");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).expect("utf-8 stdout"),
        stderr: String::from_utf8(out.stderr).expect("utf-8 stderr"),
    }
}

#[test]
fn content_json_overrides_the_generated_model() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("content.json"),
        r#"{"name":"From the override","categories":[{"id":"only","title":"Only","tagline":"","layout":"film","photos":[]}]}"#,
    )
    .expect("write");

    let run = run(dir.path(), &[("SITE_NAME", "From the environment")]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let model = run.model();
    assert_eq!(model["name"], "From the override");
    assert_eq!(model["categories"][0]["id"], "only");
    assert_eq!(
        model["categories"].as_array().map(Vec::len),
        Some(1),
        "the override replaces the key outright"
    );
    assert_eq!(
        model["contact"]["endpoint"], "api/contact",
        "keys the override leaves out keep their generated value"
    );
    assert_eq!(run.warnings().len(), 0, "{:?}", run.warnings());
}

#[test]
fn a_malformed_content_json_stops_the_server() {
    for body in [
        "{ not json",
        "",
        "[]",
        "\"a string\"",
        "{\"name\": \"unterminated\"",
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("content.json"), body).expect("write");
        let run = run(dir.path(), &[]);
        assert_eq!(
            run.code,
            Some(1),
            "{body:?} should be refused, got stdout {:?} stderr {:?}",
            run.stdout,
            run.stderr
        );
        assert!(
            run.stderr.contains("ERROR") && run.stderr.contains("content.json"),
            "{body:?}: the failure must name the file: {:?}",
            run.stderr
        );
        assert_eq!(
            run.stdout, "",
            "{body:?}: nothing is served when startup fails"
        );
    }
}

#[test]
fn a_leftover_content_js_warns_exactly_once_and_is_ignored() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("content.js"),
        "window.PORTFOLIO = { name: 'From the legacy override' };\n",
    )
    .expect("write");

    let run = run(dir.path(), &[("SITE_NAME", "From the environment")]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        run.model()["name"],
        "From the environment",
        "content.js is not read"
    );
    let warnings = run.warnings();
    assert_eq!(warnings.len(), 1, "exactly one WARN: {warnings:?}");
    assert!(
        warnings[0].contains("content.js is no longer read")
            && warnings[0].contains("content.json"),
        "the warning names the path and the replacement: {warnings:?}"
    );
}

/// Both at once: the warning still fires, and the override still applies.
#[test]
fn a_leftover_content_js_beside_a_content_json_warns_once_and_the_json_wins() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("content.js"), "window.PORTFOLIO = {};\n").expect("write");
    std::fs::write(dir.path().join("content.json"), r#"{"name":"json"}"#).expect("write");
    let run = run(dir.path(), &[]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(run.model()["name"], "json");
    assert_eq!(run.warnings().len(), 1, "{:?}", run.warnings());
}

/// Checklist item 13.
#[test]
fn galleries_naming_nothing_known_still_renders() {
    let dir = tempfile::tempdir().expect("tempdir");
    let run = run(dir.path(), &[("GALLERIES", "nope,also-nope")]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let model = run.model();
    assert_eq!(
        model["categories"].as_array().map(Vec::len),
        Some(6),
        "Node serves categories: [] here, which is the blank page"
    );
    let warnings = run.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("names no gallery that exists"),
        "{warnings:?}"
    );
}

/// The same two items over a real listener, which is what items 13 and 16 ask for.
#[test]
fn the_served_route_shows_the_same_model() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("content.json"), r#"{"slogan":"served"}"#).expect("write");

    let mut child = Command::new(env!("CARGO_BIN_EXE_darkroom"))
        .env_clear()
        .env("CONFIG_DIR", dir.path())
        .env("PHOTOS_DIR", dir.path().join("no-photos"))
        .env("GALLERIES", "nope")
        // Port 0 lets the kernel pick, and the startup line reports which.
        .env("PORT", "0")
        .env("NO_COLOR", "1")
        .current_dir(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");

    let port = {
        let stderr = child.stderr.take().expect("stderr");
        let mut reader = BufReader::new(stderr);
        let mut port = None;
        for _ in 0..10 {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if let Some(at) = line.find("listening on http://") {
                port = line[at..]
                    .trim_end()
                    .rsplit(':')
                    .next()
                    .and_then(|p| p.parse::<u16>().ok());
                break;
            }
        }
        port
    };
    let Some(port) = port else {
        let _ = child.kill();
        panic!("the server never reported a port");
    };

    let body = http_get(port, "/content.js");
    let _ = child.kill();
    let _ = child.wait();

    let json = body
        .split_once("\r\n\r\n")
        .map_or_else(String::new, |(_, b)| b.to_owned());
    assert!(
        body.starts_with("HTTP/1.1 200 "),
        "unexpected response: {body:?}"
    );
    assert!(body.contains("cache-control: no-store"), "{body:?}");
    let model: Value = serde_json::from_str(
        json.strip_prefix("window.PORTFOLIO = ")
            .and_then(|s| s.strip_suffix(";\n"))
            .unwrap_or_else(|| panic!("unexpected body: {json:?}")),
    )
    .expect("the model is JSON");
    assert_eq!(
        model["slogan"], "served",
        "content.json applies to the route too"
    );
    assert_eq!(
        model["categories"].as_array().map(Vec::len),
        Some(6),
        "and the empty-GALLERIES fix applies to the route too"
    );
}

/// One request, with no HTTP client dependency.
fn http_get(port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .expect("request");
    let mut body = Vec::new();
    stream.read_to_end(&mut body).expect("response");
    String::from_utf8_lossy(&body).into_owned()
}
