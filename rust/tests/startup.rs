//! Checklist items 13 and 16, at the level they are claimed at: the real binary and a real
//! listener, not a function call.
//!
//! - 16: `$CONFIG_DIR/content.json` overrides the generated model; a malformed one **fails loudly
//!   at startup** rather than warning or falling back; a leftover `$CONFIG_DIR/content.js` emits
//!   exactly **one** `WARN` and is otherwise ignored.
//! - 13: `GALLERIES` naming nothing that exists no longer yields an empty `categories`.
//!
//! The binary is invoked as `darkroom content-js`, which resolves the configuration exactly as
//! serving does and then prints the model, and also as a server with optional Early Hints on and off.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use darkroom::{config::Config, jsenv::Env};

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
    let mut cmd = startup_command(config_dir, "content-js");
    for (k, v) in vars {
        cmd.env(k, v);
    }
    capture(&mut cmd)
}

fn startup_command(config_dir: &Path, subcommand: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_darkroom"));
    cmd.arg(subcommand)
        .env_clear()
        .env("CONFIG_DIR", config_dir)
        .env("PHOTOS_DIR", config_dir.join("no-photos"))
        // Colourless output, so `WARN` can be counted.
        .env("NO_COLOR", "1")
        .current_dir(config_dir);
    cmd
}

fn capture(cmd: &mut Command) -> Run {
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

#[cfg(unix)]
#[test]
fn an_inaccessible_config_directory_stops_startup() {
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("config");
    std::fs::create_dir(&config).expect("create config directory");
    let override_path = config.join("content.json");
    std::fs::write(&override_path, "{}").expect("write override");
    let saved = std::fs::metadata(&config)
        .expect("directory metadata")
        .permissions();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o000))
        .expect("deny directory traversal");
    let probe = std::fs::read_to_string(&override_path);
    let mut command = startup_command(dir.path(), "check");
    command.env("CONFIG_DIR", &config);
    let out = command.output();
    std::fs::set_permissions(&config, saved).expect("restore permissions for cleanup");

    // A privileged runner can still read the file. CI and the dev container exercise this as a
    // regular user, with the process working directory outside the inaccessible directory.
    let Err(error) = probe else { return };
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    let out = out.expect("the binary runs");
    let stderr = String::from_utf8(out.stderr).expect("utf-8 stderr");
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("cannot read content.json"), "{stderr}");
    assert!(stderr.contains("Path 03: Config → /config"), "{stderr}");
    assert!(stderr.contains("app user"), "{stderr}");
    assert!(!stderr.contains(&config.display().to_string()));
    assert!(stderr.contains("Permission denied"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn a_missing_override_is_optional_but_a_dangling_symlink_fails_startup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = capture(&mut startup_command(dir.path(), "check"));
    assert_eq!(missing.code, Some(0), "{}", missing.stderr);

    let path = dir.path().join("content.json");
    std::os::unix::fs::symlink("missing.json", &path).expect("create dangling symlink");
    let dangling = capture(&mut startup_command(dir.path(), "check"));
    assert_eq!(dangling.code, Some(1), "{}", dangling.stderr);
    assert!(
        dangling.stderr.contains("cannot read content.json"),
        "{}",
        dangling.stderr
    );
}

#[test]
fn an_explicit_app_root_anchors_dotenv_and_defaults_from_another_cwd() {
    let root = tempfile::tempdir().expect("app root");
    let cwd = tempfile::tempdir().expect("working directory");
    for (base, paths, label) in [
        (root.path(), ["config", "photos"], "from app root"),
        (
            cwd.path(),
            ["local-config", "local-photos"],
            "from working directory",
        ),
    ] {
        std::fs::create_dir(base.join(paths[0])).expect("create config");
        std::fs::create_dir_all(base.join(paths[1]).join("about")).expect("create portraits");
        std::fs::write(
            base.join(paths[1])
                .join("about")
                .join(format!("{label}.jpg")),
            "",
        )
        .expect("write portrait");
        let override_json = serde_json::json!({ "slogan": label });
        std::fs::write(
            base.join(paths[0]).join("content.json"),
            override_json.to_string(),
        )
        .expect("write override");
    }
    std::fs::write(root.path().join(".env"), "SITE_NAME=App root\n").expect("app dotenv");
    std::fs::write(cwd.path().join(".env"), "SITE_NAME=Working directory\n").expect("cwd dotenv");
    let mut command = Command::new(env!("CARGO_BIN_EXE_darkroom"));
    command
        .arg("--app-root")
        .arg(root.path().join("missing/.."))
        .arg("content-js")
        .env_clear()
        .env("NO_COLOR", "1")
        .current_dir(cwd.path());

    let defaults = capture(&mut command);
    assert_eq!(defaults.code, Some(0), "{}", defaults.stderr);
    assert_eq!(defaults.model()["name"], "App root");
    assert_eq!(defaults.model()["slogan"], "from app root");
    assert_eq!(
        defaults.model()["about"]["photo"],
        "images/about/from%20app%20root.jpg"
    );

    let explicit = capture(
        command
            .env("PHOTOS_DIR", "missing/../local-photos")
            .env("CONFIG_DIR", "missing/../local-config")
            .env("CACHE_DIR", "missing/../local-cache"),
    );
    assert_eq!(explicit.code, Some(0), "{}", explicit.stderr);
    assert_eq!(explicit.model()["name"], "App root");
    assert_eq!(explicit.model()["slogan"], "from working directory");
    assert_eq!(
        explicit.model()["about"]["photo"],
        "images/about/from%20working%20directory.jpg"
    );
}

#[test]
fn startup_accepts_numeric_smtp_ports_and_rejects_invalid_settings() {
    let dir = tempfile::tempdir().expect("tempdir");
    for value in ["587.0", "5.87e2", "0x24b"] {
        let out = capture(startup_command(dir.path(), "check").env("SMTP_PORT", value));
        assert_eq!(out.code, Some(0), "{value}: {}", out.stderr);
    }
    for value in ["invalid", "587.5", "65536"] {
        let out = capture(startup_command(dir.path(), "check").env("SMTP_PORT", value));
        assert!(out.stderr.contains("465 with SMTP_SECURE=true"));
        assert_eq!(out.code, Some(1), "{value}: {}", out.stderr);
        assert!(
            out.stderr
                .contains("SMTP_PORT must be an integer from 0 through 65535"),
            "{}",
            out.stderr
        );
    }
}

#[test]
fn dotenv_decodes_invalid_utf8_in_comments_and_values() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join(".env"),
        b"# comment \xff\nSITE_NAME=Name \xff\nSITE_SLOGAN=Still loaded\n",
    )
    .expect("write dotenv");
    let out = run(dir.path(), &[]);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let model = out.model();
    assert_eq!(model["name"], "Name �");
    assert_eq!(model["slogan"], "Still loaded");
}

#[cfg(unix)]
#[test]
fn a_dangling_dotenv_is_optional() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::os::unix::fs::symlink("missing.env", dir.path().join(".env")).expect("dotenv symlink");
    let out = run(dir.path(), &[("SITE_NAME", "Inherited name")]);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert_eq!(out.model()["name"], "Inherited name");
    assert_eq!(out.warnings().len(), 0, "{}", out.stderr);
}

#[cfg(unix)]
#[test]
fn an_unreadable_dotenv_fails_startup() {
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(".env");
    std::fs::write(&path, "SITE_NAME=From the file\n").expect("write dotenv");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("deny reads");
    let probe = std::fs::read(&path);
    let out = capture(&mut startup_command(dir.path(), "check"));
    let Err(error) = probe else { return };
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(
        out.stderr.contains("cannot read .env: Permission denied"),
        "{}",
        out.stderr
    );
}

#[cfg(unix)]
#[test]
fn localized_order_uses_the_inherited_environment_before_dotenv() {
    let dir = tempfile::tempdir().expect("tempdir");
    let photos = dir.path().join("no-photos/about");
    std::fs::create_dir_all(&photos).expect("create portraits directory");
    for photo in ["ä.jpg", "z.jpg"] {
        std::fs::write(photos.join(photo), "").expect("create portrait");
    }
    std::fs::write(dir.path().join(".env"), "LANG=sv_SE.UTF-8\n").expect("write dotenv");

    let base = run(dir.path(), &[]);
    assert_eq!(base.code, Some(0), "{}", base.stderr);
    assert_eq!(base.model()["about"]["photo"], "images/about/%C3%A4.jpg");
    let swedish = run(
        dir.path(),
        &[("LC_MESSAGES", "sv_SE.UTF-8"), ("LANG", "en_US.UTF-8")],
    );
    assert_eq!(swedish.code, Some(0), "{}", swedish.stderr);
    assert_eq!(swedish.model()["about"]["photo"], "images/about/z.jpg");
    let c = run(
        dir.path(),
        &[("LC_ALL", ""), ("LC_MESSAGES", "sv_SE.UTF-8")],
    );
    assert_eq!(c.code, Some(0), "{}", c.stderr);
    assert_eq!(c.model()["about"]["photo"], "images/about/%C3%A4.jpg");
}

#[test]
fn check_counts_final_categories() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fallback = capture(startup_command(dir.path(), "check").env("GALLERIES", "nope"));
    assert_eq!(fallback.code, Some(0), "{}", fallback.stderr);
    assert!(
        fallback.stderr.contains("6 galleries"),
        "{}",
        fallback.stderr
    );

    let empty_film = capture(
        startup_command(dir.path(), "check")
            .env("GALLERIES", "film")
            .env("SHOW_PLACEHOLDERS", "false"),
    );
    assert_eq!(empty_film.code, Some(0));
    assert!(empty_film.stderr.contains("enabled IDs in GALLERIES"));
    assert!(empty_film.stderr.contains("Unraid Path 01 → /photos"));
    assert!(!empty_film.stderr.contains("featured"));

    let film = dir.path().join("no-photos/film");
    std::fs::create_dir_all(&film).expect("create film directory");
    std::fs::write(film.join("photo.jpg"), "").expect("write photo");
    let filtered = capture(startup_command(dir.path(), "check").env("SHOW_PLACEHOLDERS", "false"));
    assert_eq!(filtered.code, Some(0), "{}", filtered.stderr);
    assert!(filtered.stderr.contains("1 gallery"), "{}", filtered.stderr);

    std::fs::write(dir.path().join("content.json"),
        r#"{"categories":[{"id":"one","title":"One","layout":"film","photos":[]},{"id":"two","title":"Two","layout":"film","photos":[]}]}"#)
        .expect("write override");
    let overridden =
        capture(startup_command(dir.path(), "check").env("SHOW_PLACEHOLDERS", "false"));
    assert_eq!(overridden.code, Some(0), "{}", overridden.stderr);
    assert!(
        overridden.stderr.contains("2 galleries"),
        "{}",
        overridden.stderr
    );
}

#[test]
fn check_rejects_invalid_merged_fields() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (body, field) in [
        (r#"{"name":7}"#, "name"),
        (r#"{"slogan":null}"#, "slogan"),
        (r#"{"about":{"photo":"portrait.jpg"}}"#, "about.bio"),
        (r#"{"about":{"photo":null,"bio":"About"}}"#, "about.photo"),
        (r#"{"socials":{}}"#, "socials"),
        (
            r#"{"socials":[{"type":"","url":"https://example.org"}]}"#,
            "socials[0].type",
        ),
        (r#"{"contact":null}"#, "contact"),
        (r#"{"contact":{"email":42}}"#, "contact.email"),
        (r#"{"markPlaceholders":"false"}"#, "markPlaceholders"),
        (r#"{"autoScanFolders":0}"#, "autoScanFolders"),
        (r#"{"categories":null}"#, "categories"),
        (r#"{"categories":[]}"#, "categories"),
        (r#"{"categories":[null]}"#, "categories[0]"),
        (
            r#"{"categories":[{"id":"film","title":"Film","layout":false,"photos":[]}]}"#,
            "categories[0].layout",
        ),
        (
            r#"{"categories":[{"id":"film","title":"Film","layout":"film","photos":{}}]}"#,
            "categories[0].photos",
        ),
        (
            r#"{"categories":[{"id":"film","title":"Film","layout":"film","photos":[{"src":"image.jpg","w":100,"h":0}]}]}"#,
            "categories[0].photos[0].h",
        ),
    ] {
        std::fs::write(dir.path().join("content.json"), body).expect("write override");
        let out = capture(&mut startup_command(dir.path(), "check"));
        assert_eq!(out.code, Some(1), "{body}: {}", out.stderr);
        assert!(
            out.stderr
                .contains(&format!("content.json: {field} must be ")),
            "{}",
            out.stderr
        );
    }
}

#[test]
fn a_partial_override_keeps_generated_and_unknown_fields() {
    let dir = tempfile::tempdir().expect("tempdir");
    let body = serde_json::json!({
        "about": { "photo": "portrait.jpg", "bio": "About", "custom": true },
        "contact": { "email": "someone@example.org" },
        "categories": [{
            "id": "film", "title": "Film", "layout": "film",
            "photos": [{ "src": "image.jpg", "w": 200, "h": 100, "credit": "Photographer" }]
        }],
        "extension": { "value": 42 }
    });
    std::fs::write(dir.path().join("content.json"), body.to_string()).expect("write override");
    let out = run(dir.path(), &[("SITE_NAME", "From the environment")]);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let model = out.model();
    assert_eq!(model["name"], "From the environment");
    assert_eq!(model["socials"], serde_json::json!([]));
    for (key, value) in body.as_object().expect("override object") {
        assert_eq!(&model[key], value);
    }
    let check = capture(&mut startup_command(dir.path(), "check"));
    assert_eq!(check.code, Some(0), "{}", check.stderr);
}

#[cfg(unix)]
#[test]
fn inherited_non_utf8_uses_replacement_and_preserves_dotenv_precedence() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join(".env"),
        "SITE_NAME=From the file\nSITE_SLOGAN=Fallback slogan\nABOUT_BIO=From the file\n",
    )
    .expect("write dotenv");
    let out = capture(
        startup_command(dir.path(), "content-js")
            .env("SITE_NAME", OsStr::from_bytes(b" \xf0\x90\x80Y \xff "))
            .env("ABOUT_BIO", "")
            .env(
                OsStr::from_bytes(b"SITE_SLOGAN\xff"),
                OsStr::from_bytes(b"\xff"),
            ),
    );
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let model = out.model();
    assert_eq!(model["name"], "�Y �");
    assert_eq!(model["slogan"], "Fallback slogan");
    assert_eq!(model["about"]["bio"], darkroom::config::DEFAULT_BIO);
}

#[test]
fn environment_and_config_debug_hide_values() {
    let mut env = Env::empty();
    env.set("GMAIL_USER", "private-user")
        .set("GMAIL_APP_PASSWORD", "private-password")
        .set("CONTACT_TO", "private-recipient")
        .set("SITE_NAME", "private-site-name")
        .set("OTHER", "private-unrelated-value");
    let config = Config::from_env(&env, &["film"]).expect("valid config");
    assert_eq!(config.mail.password, "private-password");
    for dump in [
        format!("{env:?}"),
        format!("{config:#?}"),
        format!("{:?}", config.mail),
    ] {
        assert!(
            !dump.contains("private-"),
            "debug output exposed an environment value"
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

#[test]
fn a_legacy_override_warns_once_even_when_content_json_fails_startup() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("content.js"), "window.PORTFOLIO = {};\n").expect("legacy file");
    for (body, error) in [
        ("{ malformed", "is not valid JSON"),
        (
            r#"{"categories":null}"#,
            "categories must be a non-empty array",
        ),
    ] {
        std::fs::write(dir.path().join("content.json"), body).expect("override file");
        let out = run(dir.path(), &[]);
        assert_eq!(out.code, Some(1), "{}", out.stderr);
        assert_eq!(out.stdout, "");
        let warnings = out.warnings();
        assert_eq!(warnings.len(), 1, "{}", out.stderr);
        assert!(
            warnings[0].contains("content.js is no longer read"),
            "{}",
            out.stderr
        );
        let warning_at = out.stderr.find(" WARN").expect("warning");
        let error_at = out.stderr.find(" ERROR").expect("error");
        assert!(warning_at < error_at, "{}", out.stderr);
        assert!(out.stderr[error_at..].contains(error), "{}", out.stderr);
    }
}

#[cfg(unix)]
#[test]
fn a_dangling_legacy_override_warns_once_even_if_the_new_override_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::os::unix::fs::symlink("missing.js", dir.path().join("content.js"))
        .expect("legacy symlink");
    let override_path = dir.path().join("content.json");
    for (body, expected) in [
        (None, "From env"),
        (Some(r#"{"name":"From JSON"}"#), "From JSON"),
    ] {
        if let Some(body) = body {
            std::fs::write(&override_path, body).expect("valid override");
        }
        let out = run(dir.path(), &[("SITE_NAME", "From env")]);
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        assert_eq!(out.model()["name"], expected);
        let warnings = out.warnings();
        assert_eq!(warnings.len(), 1, "{}", out.stderr);
        assert!(
            warnings[0].contains("content.js is no longer read"),
            "{}",
            out.stderr
        );
    }
    std::fs::write(&override_path, r#"{"categories":null}"#).expect("invalid override");
    let out = run(dir.path(), &[]);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert_eq!(out.stdout, "");
    let warnings = out.warnings();
    assert_eq!(warnings.len(), 1, "{}", out.stderr);
    assert!(
        warnings[0].contains("content.js is no longer read"),
        "{}",
        out.stderr
    );
    let warning_at = out.stderr.find(" WARN").expect("warning");
    let error_at = out.stderr.find(" ERROR").expect("error");
    assert!(warning_at < error_at, "{}", out.stderr);
    assert!(
        out.stderr[error_at..].contains("categories must be a non-empty array"),
        "{}",
        out.stderr
    );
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

#[test]
fn check_explains_how_to_keep_originals_protected() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut check = startup_command(dir.path(), "check");
    check.env("PROTECT_ORIGINALS", " Unmarked ");
    assert_eq!(capture(&mut check).code, Some(0));
    let file = dir.path().join("appearance.json");
    std::fs::write(&file, r#"{"protectOriginals":"unmarkd"}"#)?;
    assert_eq!(capture(&mut check).code, Some(1));
    std::fs::write(&file, r#"{"protectOriginals":"unmarked"}"#)?;
    check.env("PROTECT_ORIGINALS", "inherit");
    assert_eq!(capture(&mut check).code, Some(0));
    check.env("PROTECT_ORIGINALS", "unmarkd");
    assert_eq!(capture(&mut check).code, Some(1));
    check.env("PROTECT_ORIGINALS", "true");
    let missing = capture(&mut check);
    assert_eq!(missing.code, Some(1));
    assert!(missing.stderr.contains("Path 03: Config → /config"));
    assert!(missing.stderr.contains("requires watermark.png"));
    assert!(!missing.stderr.contains(&dir.path().display().to_string()));
    let mark = dir.path().join("watermark.png");
    std::fs::write(&mark, b"private-pixels")?;
    let broken = capture(&mut check);
    assert_eq!(broken.code, Some(1));
    assert!(broken.stderr.contains("static PNG"));
    assert!(broken.stderr.contains("Resize"));
    assert!(broken.stderr.contains("16 MiB decoded"));
    assert!(!broken.stderr.contains("private-pixels"));
    check.env("PROTECT_ORIGINALS", "unmarked");
    assert_eq!(capture(&mut check).code, Some(1));
    check.env("PROTECT_ORIGINALS", "true");
    std::fs::write(mark, include_bytes!("../../assets/icon.png"))?;
    let ready = capture(&mut check);
    assert_eq!(ready.code, Some(0), "{}", ready.stderr);
    assert_eq!(ready.warnings(), [] as [&str; 0]);
    assert!(ready.stderr.contains("configuration is usable"));
    Ok(())
}

#[test]
fn check_rejects_invalid_appearance_but_a_bad_logo_only_warns() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("appearance.json");
    std::fs::write(&file, r#"{"theme":"private-value"}"#)?;
    let bad = capture(&mut startup_command(dir.path(), "check"));
    assert_eq!(bad.code, Some(1));
    assert!(bad.stderr.contains("appearance.json"));
    assert!(bad.stderr.contains("classic, auto, ocean, forest or ember"));
    assert!(!bad.stderr.contains("private-value"));
    std::fs::write(&file, r#"{"theme":"ember"}"#)?;
    std::fs::write(dir.path().join("logo.png"), b"not a logo")?;
    let usable = capture(&mut startup_command(dir.path(), "check"));
    assert_eq!(usable.code, Some(0));
    assert!(
        usable
            .warnings()
            .iter()
            .any(|line| line.contains("logo.png"))
    );
    Ok(())
}

#[test]
fn the_served_page_shows_the_same_model() {
    check_served_page(false, "modern", &[]);
    check_served_page(true, "modern", &["InterVariable"]);
    check_served_page(true, "editorial", &["playfair-display", "source-sans-3"]);
    check_served_page(true, "", &["cormorant-garamond", "InterVariable"]);
}

fn server_command(root: &Path, configured: bool) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_darkroom"));
    command.env_clear();
    if configured {
        let photos = root.join("private-photos");
        std::fs::create_dir(&photos).expect("photos folder");
        command
            .env("PHOTOS_DIR", photos)
            .env("GMAIL_USER", "private-sender@example.org")
            .env("CONTACT_TO", "private-recipient@example.org")
            .env("GMAIL_APP_PASSWORD", "private-placeholder");
    } else {
        let parent = root.join("private-parent");
        std::fs::write(&parent, b"not a directory").expect("non-directory parent");
        command
            .env("PHOTOS_DIR", parent.join("private-photos"))
            .env("GALLERIES", "private-gallery");
    }
    command
        .env("SITE_NAME", "private-name")
        .env("CONFIG_DIR", root)
        .current_dir(root);
    command
}

fn check_startup_log(log: &str, root: &Path, configured: bool) {
    let expected = option_env!("DARKROOM_BUILD_INFO")
        .filter(|info| !info.is_empty())
        .unwrap_or("version=local revision=unknown build-date=unknown");
    assert_eq!(
        log.matches(&format!("Darkroom {expected}")).count(),
        1,
        "{log}"
    );
    assert!(
        log.contains("Supports gallery layouts, photo captions, watermarks and publication checks")
    );
    assert!(!log.contains("private-"));
    assert!(!log.contains(&root.display().to_string()));
    if configured {
        assert!(log.contains("contact form is configured"), "{log}");
        assert!(!log.contains(" WARN"), "{log}");
    } else {
        assert!(log.contains("Path 01: Photos → /photos"), "{log}");
        assert!(log.contains("cannot inspect PHOTOS_DIR"), "{log}");
        assert!(
            log.contains("Polling instead. Check the folder mapping"),
            "{log}"
        );
        assert!(log.contains("contact form is OFF"), "{log}");
        assert!(log.contains("GMAIL_APP_PASSWORD"), "{log}");
    }
}

fn check_served_page(early: bool, preset: &str, fonts: &[&str]) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("content.json"), r#"{"slogan":"served"}"#).expect("write");
    std::fs::write(
        dir.path().join("appearance.json"),
        include_bytes!("../../appearance.example.json"),
    )
    .expect("appearance file");

    // Exercise both clean startup and recoverable warnings with the existing listeners.
    let mut child = server_command(dir.path(), early)
        .env("DARKROOM_BUILD_INFO", "private-runtime-override")
        .env("EARLY_HINTS", early.to_string())
        .env("TYPOGRAPHY", preset)
        // Port 0 lets the kernel pick, and the startup line reports which.
        .env("PORT", "0")
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");

    let mut log = String::new();
    let port = {
        let stderr = child.stderr.take().expect("stderr");
        let mut reader = BufReader::new(stderr);
        let mut port = None;
        for _ in 0..12 {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            log.push_str(&line);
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

    // Use the live listener's assigned port, with a different working directory
    // so the healthcheck has to honor --app-root when it reads .env.
    let dotenv = dir.path().join(".env");
    std::fs::write(&dotenv, format!("PORT={port}\n")).expect("write healthcheck port");
    let mut probe = Command::new(env!("CARGO_BIN_EXE_darkroom"));
    probe
        .env_clear()
        .arg("--app-root")
        .arg(dir.path())
        .arg("--healthcheck");
    let from_file = probe.output().expect("healthcheck from .env");
    std::fs::write(dotenv, "PORT=0\n").expect("write conflicting port");
    let inherited = probe
        .env("PORT", port.to_string())
        .output()
        .expect("healthcheck with inherited PORT");
    let body = http_get(port, "/");
    let retired = http_get(port, "/content.js");
    let _ = child.kill();
    let _ = child.wait();
    check_startup_log(&log, dir.path(), early);
    assert!(from_file.status.success(), "{from_file:?}");
    assert!(from_file.stderr.is_empty(), "{from_file:?}");
    assert!(inherited.status.success(), "{inherited:?}");
    assert!(retired.starts_with("HTTP/1.1 404 "));
    let response = if early {
        let (hint, response) = body.split_once("\r\n\r\n").expect("hint");
        let mut lines = hint.lines();
        assert_eq!(lines.next(), Some("HTTP/1.1 103 Early Hints"));
        for stem in fonts {
            let line = lines.next().expect("font hint");
            assert!(line.starts_with(&format!("Link: </assets/{stem}.")));
            let (url, params) = line[7..].split_once('>').expect("link");
            assert_eq!(
                params,
                "; rel=preload; as=font; type=\"font/woff2\"; crossorigin"
            );
            assert!(response.contains(&format!("href=\"{url}\" as=\"font\"")));
        }
        assert_eq!(lines.next(), None);
        assert_eq!(response.matches("as=\"font\"").count(), fonts.len());
        response
    } else {
        &body
    };
    assert!(response.starts_with("HTTP/1.1 200 "));
    assert!(response.contains("cache-control: no-cache"));
    assert!(response.contains(">served</span>"));
    for id in darkroom::content::default_gallery_ids() {
        assert!(response.contains(&format!("href=\"/{id}\"")));
    }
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

#[test]
fn check_warns_about_invalid_icons_without_failing() {
    let dir = tempfile::tempdir().expect("config");
    let path = dir.path().join("favicon.png");
    let png = include_bytes!("../../assets/icon.png");
    for bytes in [&[][..], &png[..8], &png[..png.len() - 1]] {
        std::fs::write(&path, bytes).expect("partial icon");
        let out = capture(&mut startup_command(dir.path(), "check"));
        assert_eq!(out.code, Some(0));
        assert_eq!(out.warnings().len(), 1);
        assert!(out.stderr.contains("cannot use favicon.png"));
        assert!(!out.stderr.contains(&dir.path().display().to_string()));
    }
    std::fs::write(&path, png).expect("complete icon");
    let out = capture(&mut startup_command(dir.path(), "check"));
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(!out.stderr.contains("favicon.png"));
}

struct Server(std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    #[track_caller]
    fn wait_for_refresh(&mut self, test: impl Fn() -> bool) {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(12);
        while !test() {
            if let Some(status) = self.0.try_wait().expect("server status") {
                panic!("server exited before refresh: {status}");
            }
            assert!(Instant::now() < deadline, "watched refresh before polling");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[test]
fn closed_stderr_does_not_stop_the_photo_watcher() -> std::io::Result<()> {
    use std::fs;

    let root = tempfile::tempdir()?;
    let photos = root.path().join("photos/featured");
    fs::create_dir_all(&photos)?;
    image::RgbaImage::new(401, 8)
        .save(photos.join("first.png"))
        .expect("synthetic photo");
    let cache = root.path().join("cache");
    let manifest = cache.join("manifest.json");
    // Break the pipe before the first log, independent of which task runs first.
    let (reader, writer) = std::io::pipe()?;
    drop(reader);
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_darkroom"))
            .env_clear()
            .env("CACHE_DIR", cache)
            .env("GALLERIES", "featured")
            .env("PORT", "0")
            .current_dir(root.path())
            .stderr(writer)
            .spawn()?,
    );
    // A published variant proves the watcher has started its encoder queue.
    let listed = |name| fs::read_to_string(&manifest).is_ok_and(|s| s.contains(name));
    server.wait_for_refresh(|| listed(".webp"));
    fs::write(
        photos.join("second.jpg"),
        include_bytes!("fixtures/wide.jpeg"),
    )?;
    server.wait_for_refresh(|| listed("featured/second.jpg"));
    Ok(())
}

#[test]
fn first_health_response_covers_writes_in_every_watched_gallery() -> std::io::Result<()> {
    use std::fs;
    use std::io::Write;
    use std::time::Duration;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("photos/featured");
    fs::create_dir_all(&dir)?;
    for i in 0..800 {
        fs::create_dir(root.path().join(format!("photos/{i}")))?;
    }
    let names = ["open1.jpg", "open2.jpg", "open3.jpg", "open4.jpg"];
    let photos =
        names.map(|name| serde_json::json!({"src":format!("images/featured/{name}"),"w":1,"h":1}));
    let model = serde_json::json!({"autoScanFolders":false,"categories":[{"id":"featured","layout":"film","title":"Featured","photos":photos}]});
    fs::create_dir(root.path().join("config"))?;
    fs::write(root.path().join("config/content.json"), model.to_string())?;
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_darkroom"))
            .env_clear()
            .env("CACHE_DIR", root.path().join("cache"))
            .env("PORT", "0")
            .env("NO_COLOR", "1")
            .current_dir(root.path())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    let log = BufReader::new(server.0.stderr.take().expect("stderr"));
    let port = log
        .lines()
        .map_while(Result::ok)
        .find_map(|line| {
            let (_, url) = line.split_once("listening on http://")?;
            url.trim().rsplit_once(':')?.1.parse::<u16>().ok()
        })
        .expect("server started");
    assert!(http_get(port, "/healthz").starts_with("HTTP/1.1 200 "));
    let jpeg = include_bytes!("fixtures/wide.jpeg");
    let mut files = Vec::new();
    for name in names {
        let mut file = fs::File::create(dir.join(name))?;
        file.write_all(&jpeg[..264])?;
        files.push(file);
    }
    std::thread::sleep(Duration::from_millis(1700));
    fs::write(dir.join("sibling.jpg"), jpeg)?;
    server.wait_for_refresh(|| http_get(port, "/images/featured/").contains("sibling.jpg"));
    let index = || fs::read_to_string(root.path().join("cache/manifest.json")).expect("manifest");
    let page = http_get(port, "/");
    let pending = index();
    for name in names {
        assert!(
            !pending.contains(name) && !page.contains(name),
            "health must cover the first open copy of {name}"
        );
    }
    for mut file in files {
        file.write_all(&jpeg[264..])?;
    }
    server.wait_for_refresh(|| {
        let page = http_get(port, "/");
        names
            .iter()
            .all(|name| page.contains(&format!("{name}?v=")))
    });
    Ok(())
}
