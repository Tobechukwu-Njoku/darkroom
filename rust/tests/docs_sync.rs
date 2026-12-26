//! Checklist item 14: `.env.example`, the README table, the Unraid template and the code list one
//! identical set of settings.
//!
//! This was HANDOFF item 5 — "settings documented in four places that can drift" — and it had been
//! a prose rule since before the rewrite. It is a test now, and it fails in both directions: a
//! setting `src/vars.rs` lists that a file does not document, and a setting a file documents that
//! `src/vars.rs` does not list. Deliberate absences are the `exempt` entries in that list, each
//! with its reason, so an exemption is a line of code someone has to write rather than a silence.
//!
//! Unraid also uses the default to build dropdowns, so check its choices and initial values.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use darkroom::vars::{NOT_SETTINGS, Place, VARS, canonical, find};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crate sits inside the repository")
        .to_path_buf()
}

fn read(relative: &str) -> String {
    let path = repo().join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Variable-shaped tokens: `SCREAMING_SNAKE`, at least four characters, with the
/// `GALLERY_<ID>_…` family folded together. `NOT_SETTINGS` filters the all-caps words the
/// documentation uses for other things.
fn is_variable_shaped(token: &str) -> bool {
    token.len() >= 4
        && token.starts_with(|c: char| c.is_ascii_uppercase())
        // `<` and `>` are allowed so the README's `GALLERY_<ID>_TITLE` row is seen as the family
        // it names rather than skipped as prose.
        && token
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '<' | '>'))
        && !NOT_SETTINGS.contains(&token)
}

/// `.env.example`: every assignment, including the commented-out ones, which is how the file
/// offers alternatives (`# ABOUT_LOCATION=…`).
fn env_example() -> BTreeSet<String> {
    read(".env.example")
        .lines()
        .filter_map(|line| {
            let line = line.trim_start().trim_start_matches('#').trim_start();
            let (name, _) = line.split_once('=')?;
            let name = name.trim();
            is_variable_shaped(name).then(|| canonical(name).to_owned())
        })
        .collect()
}

/// The README: every variable-shaped token in a code span inside a table row.
fn readme() -> BTreeSet<String> {
    read("README.md")
        .lines()
        .filter(|line| line.trim_start().starts_with('|'))
        .flat_map(|line| {
            line.split('`')
                .skip(1)
                .step_by(2)
                .flat_map(|span| {
                    span.split([',', ' ', '/'])
                        .map(str::trim)
                        .filter(|t| is_variable_shaped(t))
                        .map(|t| canonical(t).to_owned())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The Unraid template: the `Target` of every `Config` element whose `Type` is `Variable`.
fn unraid() -> BTreeSet<String> {
    read("unraid/Darkroom.xml")
        .lines()
        .filter(|line| line.contains("Type=\"Variable\""))
        .filter_map(|line| {
            let (_, after) = line.split_once("Target=\"")?;
            let (target, _) = after.split_once('"')?;
            is_variable_shaped(target).then(|| canonical(target).to_owned())
        })
        .collect()
}

fn unraid_choices(target: &str) -> String {
    let numbers = |start: u8, end: u8| {
        (start..=end)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join("|")
    };
    match target {
        "SHOW_PLACEHOLDERS" | "MARK_PLACEHOLDERS" | "SMTP_SECURE" => "true|false".into(),
        "TRUST_PROXY" | "HSTS_ENABLED" | "EARLY_HINTS" | "SHOW_EXIF" => "false|true".into(),
        "ENCODE_CONCURRENCY" => format!("2|1|{}", numbers(3, 8)),
        "TRUST_PROXY_HOPS" => numbers(1, 32),
        // Empty overrides inherit appearance.json, including protection of originals.
        "TYPOGRAPHY" => {
            "|modern|editorial|gallery|scandinavian|cinematic|documentary|analog|natural".into()
        }
        "THEME" => "|classic|auto|ocean|forest|ember".into(),
        "CORNER_RADIUS" => format!("|{}", numbers(0, 32)),
        "GALLERY_SPACING" => format!("|{}", numbers(4, 32)),
        "NAME_SIZE" => format!("|{}", numbers(16, 36)),
        "LOGO_SIZE" => format!("|{}", numbers(24, 80)),
        "WATERMARK_POSITION" => "|bottom-right|bottom-left|top-right|top-left|center".into(),
        "WATERMARK_SIZE" => format!("|{}", numbers(5, 50)),
        "WATERMARK_OPACITY" => format!("|{}", numbers(1, 100)),
        "PROTECT_ORIGINALS" => "|false|true".into(),
        // Explicit empty IDs would fail validation on a root start.
        "PUID" => "99".into(),
        "PGID" => "100".into(),
        "TRUSTED_PROXIES" => {
            "127.0.0.0/8,::1/128,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,fc00::/7".into()
        }
        "GALLERIES" | "SMTP_HOST" | "SMTP_PORT" => find(target).expect("registered").default.into(),
        _ => String::new(),
    }
}

#[test]
fn unraid_selects_the_first_choice_and_passes_only_that_value() {
    let mut env = darkroom::jsenv::Env::empty();
    for line in read("unraid/Darkroom.xml").lines().map(str::trim) {
        if !line.starts_with("<Config ") {
            continue;
        }
        let (tag, body) = line.split_once('>').expect("Config opening tag");
        let attr = |key: &str| {
            tag.split_once(&format!(" {key}=\""))
                .and_then(|(_, rest)| rest.split_once('"'))
                .expect("Config attribute")
                .0
        };
        let target = attr("Target");
        let default = attr("Default");
        let current = body.strip_suffix("</Config>").expect("Config closing tag");
        assert_eq!(Some(current), default.split('|').next(), "{target}");
        if attr("Type") == "Variable" {
            assert_eq!(default, unraid_choices(target), "{target}");
            assert!(!env.has(target), "duplicate {target}");
            env.set(target, current);
            if target == "GMAIL_APP_PASSWORD" {
                assert_eq!(attr("Mask"), "true");
            }
        } else {
            assert!(!default.contains('|'), "{target}");
        }
    }
    let config =
        |env| darkroom::config::Config::from_env(env, &["featured"]).expect("valid config");
    let selected = config(&env);
    let defaults = config(&darkroom::jsenv::Env::empty());
    assert_eq!(selected.show_placeholders, defaults.show_placeholders);
    assert_eq!(selected.mark_placeholders, defaults.mark_placeholders);
    assert_eq!(selected.show_exif, defaults.show_exif);
    assert_eq!(selected.mail.secure, defaults.mail.secure);
    assert_eq!(selected.trust_proxy, defaults.trust_proxy);
    assert_eq!(selected.http.hsts_enabled, defaults.http.hsts_enabled);
    assert_eq!(selected.http.early_hints, defaults.http.early_hints);
    assert_eq!(selected.encode_concurrency, defaults.encode_concurrency);
}

fn sets() -> Vec<(Place, BTreeSet<String>)> {
    vec![
        (Place::EnvExample, env_example()),
        (Place::Readme, readme()),
        (Place::Unraid, unraid()),
    ]
}

/// How each place is named in a failure message.
fn label(place: Place) -> &'static str {
    match place {
        Place::EnvExample => ".env.example",
        Place::Readme => "the README settings table",
        Place::Unraid => "unraid/Darkroom.xml",
    }
}

#[test]
fn every_setting_is_documented_everywhere_it_should_be() {
    let found = sets();
    let mut problems = Vec::new();

    for var in VARS {
        for (place, documented) in &found {
            let present = documented.contains(var.name);
            match (var.required_in(*place), present) {
                (true, false) => {
                    problems.push(format!("{} is missing from {}", var.name, label(*place)));
                }
                (false, true) => {
                    problems.push(format!(
                        "{} is in {} but src/vars.rs says it is exempt there ({})",
                        var.name,
                        label(*place),
                        var.reason(*place).unwrap_or("no reason given")
                    ));
                }
                _ => {}
            }
        }
    }

    for (place, documented) in &found {
        for name in documented {
            if find(name).is_none() {
                problems.push(format!(
                    "{} appears in {} but is not listed in src/vars.rs",
                    name,
                    label(*place)
                ));
            }
        }
    }

    assert_eq!(
        problems,
        Vec::<String>::new(),
        "settings have drifted:\n  {}",
        problems.join("\n  ")
    );
}

/// The readers have to actually find something, or the test above passes by reading nothing.
#[test]
fn each_reader_finds_a_plausible_number_of_settings() {
    for (place, documented) in &sets() {
        assert!(
            documented.len() >= 20,
            "{} yielded only {} settings, so the reader is probably broken: {documented:?}",
            label(*place),
            documented.len()
        );
    }
}

#[test]
fn offline_editor_warns_before_replacing_protection_settings() {
    let html = read("appearance.html");
    for button in ["download", "reset", "import"] {
        assert!(html.contains(&format!(r#"id="{button}" aria-describedby="protection""#)));
    }
    let warning = html
        .split_once(r#"<p id="protection">"#)
        .expect("warning")
        .1
        .split_once("</p>")
        .expect("end")
        .0;
    for text in [
        "Import your current",
        "Reset keeps active protection",
        "make originals public",
        "PROTECT_ORIGINALS=true",
    ] {
        assert!(warning.contains(text), "{text}");
    }
    assert!(html.contains("A watermark alone leaves originals public"));
    assert!(html.contains("missing <code>watermark.png</code> stops startup"));
    assert!(html.contains("fully transparent PNG stops startup either way"));
}

#[test]
fn container_and_proxy_settings_are_documented() {
    let found = sets();
    for name in [
        "HSTS_ENABLED",
        "EARLY_HINTS",
        "ENCODE_CONCURRENCY",
        "TRUST_PROXY_HOPS",
        "TRUSTED_PROXIES",
        "PUID",
        "PGID",
    ] {
        assert!(find(name).is_some(), "{name} is not listed in src/vars.rs");
        for place in [Place::EnvExample, Place::Readme, Place::Unraid] {
            assert!(
                found
                    .iter()
                    .find(|(p, _)| *p == place)
                    .is_some_and(|(_, set)| set.contains(name)),
                "{name} is missing from {}",
                label(place)
            );
        }
    }
}
