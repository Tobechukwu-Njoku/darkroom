//! Checklist item 14: `.env.example`, the README table, the Unraid template and the code list one
//! identical set of settings.
//!
//! This was HANDOFF item 5 — "settings documented in four places that can drift" — and it had been
//! a prose rule since before the rewrite. It is a test now, and it fails in both directions: a
//! setting `src/vars.rs` lists that a file does not document, and a setting a file documents that
//! `src/vars.rs` does not list. Deliberate absences are the `exempt` entries in that list, each
//! with its reason, so an exemption is a line of code someone has to write rather than a silence.
//!
//! What it does **not** check is the default each file prints: the four write defaults in four
//! formats (`true|false` in the Unraid template, `*(empty)*` in the README). Names are what drift.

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

/// The Node server: `env('NAME'`, `flag('NAME'` and `process.env.NAME`, plus the ten social
/// variables, whose names `server.js` builds from its own `SOCIAL_TYPES` list with a template
/// literal. Expanding that list here is what makes the social set agree four ways too.
fn node_code() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for file in ["server.js", "mailer.js"] {
        let text = read(file);
        for (pattern, closing) in [
            ("env('", Some('\'')),
            ("flag('", Some('\'')),
            ("process.env.", None),
        ] {
            let mut rest = text.as_str();
            while let Some(at) = rest.find(pattern) {
                rest = &rest[at + pattern.len()..];
                let name: String = match closing {
                    Some(quote) => rest.chars().take_while(|c| *c != quote).collect(),
                    None => rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect(),
                };
                if is_variable_shaped(&name) {
                    found.insert(canonical(&name).to_owned());
                }
            }
        }
        for kind in social_types(&text) {
            found.insert(format!("SOCIAL_{}", kind.to_uppercase()));
        }
    }
    found
}

/// The quoted members of a `const SOCIAL_TYPES = [...]` declaration, if the file has one.
fn social_types(text: &str) -> Vec<String> {
    let Some(at) = text.find("SOCIAL_TYPES") else {
        return Vec::new();
    };
    let rest = &text[at..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let Some(close) = rest[open..].find(']') else {
        return Vec::new();
    };
    rest[open..open + close]
        .split('\'')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn sets() -> Vec<(Place, BTreeSet<String>)> {
    vec![
        (Place::EnvExample, env_example()),
        (Place::Readme, readme()),
        (Place::Unraid, unraid()),
        (Place::NodeCode, node_code()),
    ]
}

/// How each place is named in a failure message.
fn label(place: Place) -> &'static str {
    match place {
        Place::EnvExample => ".env.example",
        Place::Readme => "the README settings table",
        Place::Unraid => "unraid/Darkroom.xml",
        Place::NodeCode => "server.js / mailer.js",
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

/// The variables the rewrite adds (design §1.4) are documented from this change onward, before
/// the code that reads them lands, so the four sets never diverge again.
#[test]
fn the_new_variables_are_documented_already() {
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
