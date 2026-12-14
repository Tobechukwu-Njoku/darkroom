//! Golden files for the content model: checklist items 8 and 22, and a record of the serialisation
//! item 15 compares live.
//!
//! The golden form is the body `/content.js` serves, byte for byte, because that is the artefact
//! two servers are diffed on. Rendered HTML comes with the pages, a later change; until then the
//! model *is* the rendered output, and these files are what a reviewer reads to see what an empty
//! gallery produces.
//!
//! Regenerate with `UPDATE_GOLDEN=1 cargo test --test golden`, and read the diff before committing
//! it: a golden file nobody looks at proves only that the code did not change.

use std::path::{Path, PathBuf};

use darkroom::config::Config;
use darkroom::content::{build, default_gallery_ids};
use darkroom::jsenv::Env;
use darkroom::photos::{FixedPhotos, NoPhotos, Photos};

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn check(name: &str, vars: &[(&str, &str)], photos: &dyn Photos) {
    let mut env = Env::empty();
    for (k, v) in vars {
        env.set(k, *v);
    }
    let cfg = Config::from_env(&env, &default_gallery_ids()).expect("valid config");
    let actual = build(&cfg, photos).to_content_js();
    let path = golden_path(name);

    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).expect("write the golden file");
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e} — run with UPDATE_GOLDEN=1", path.display()));
    assert!(
        expected == actual,
        "{} is out of date. First difference at byte {}.\n--- expected\n{}\n--- actual\n{}",
        path.display(),
        expected
            .bytes()
            .zip(actual.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| expected.len().min(actual.len())),
        head(&expected),
        head(&actual)
    );
}

fn head(s: &str) -> String {
    s.lines().take(40).collect::<Vec<_>>().join("\n")
}

/// Checklist item 22: an empty gallery renders placeholder photos — all 93 of them, from
/// `defaults.json`, now pointing at tiles this binary serves itself.
#[test]
fn empty_galleries_render_placeholders() {
    check(
        "empty-galleries.js",
        &[("GALLERIES", "featured,film")],
        &NoPhotos,
    );
}

/// Checklist item 8: the only difference between these two is the `markPlaceholders` flag the tag
/// is drawn from.
#[test]
fn mark_placeholders_on_and_off() {
    check(
        "mark-placeholders-on.js",
        &[("GALLERIES", "film")],
        &NoPhotos,
    );
    check(
        "mark-placeholders-off.js",
        &[("GALLERIES", "film"), ("MARK_PLACEHOLDERS", "false")],
        &NoPhotos,
    );
}

/// A fully configured site, as a record of every part of the model at once: overrides, socials,
/// the about block, and a gallery with photos sitting beside one without.
#[test]
fn a_fully_configured_site() {
    let photos = FixedPhotos::default()
        .with("about", &["02-me.jpg", "01 me & the sea.jpg"])
        .with("film", &["01-roll.jpg"]);
    check(
        "configured.js",
        &[
            ("SITE_NAME", "  Ada Lovelace  "),
            ("SITE_SLOGAN", "Light, patience and a little luck"),
            ("ABOUT_BIO", "Analytical engines by day."),
            ("ABOUT_CITY", "London"),
            ("ABOUT_COUNTRY", "England"),
            ("GALLERIES", "film,fauna,film"),
            ("GALLERY_FAUNA_TITLE", "Wildlife"),
            ("GALLERY_FILM_TAGLINE", "Grain and patience"),
            ("SOCIAL_INSTAGRAM", "https://instagram.com/handle"),
            ("SOCIAL_X", "not a url"),
            ("SOCIAL_EMAIL", "mailto:someone@example.com"),
            ("MARK_PLACEHOLDERS", "0"),
        ],
        &photos,
    );
}
