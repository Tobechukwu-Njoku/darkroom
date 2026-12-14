//! Every setting the server reads, resolved once from an [`Env`].
//!
//! The semantics are design §1.4's, down to the three boolean dialects (see [`crate::jsenv`]) and
//! the validation each social link goes through. Nothing here touches the filesystem except to
//! resolve the three directory paths, so a configuration can be built and asserted on in a test.

use std::path::{Path, PathBuf};

use crate::jsenv::{Env, strip_js_space};

/// The social links the site knows, in the order they are rendered.
pub const SOCIAL_TYPES: [&str; 10] = [
    "instagram",
    "x",
    "facebook",
    "linkedin",
    "behance",
    "flickr",
    "youtube",
    "500px",
    "linktree",
    "email",
];

/// Mail settings. Parsed here; used by the contact form, which is a later change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    /// `GMAIL_USER`.
    pub user: String,
    /// `GMAIL_APP_PASSWORD`, with every kind of whitespace removed.
    pub password: String,
    /// `SMTP_HOST`.
    pub host: String,
    /// `SMTP_PORT`.
    pub port: u16,
    /// `SMTP_SECURE`, in its own dialect: anything but the exact string `false` is secure.
    pub secure: bool,
}

/// Which galleries to render.
///
/// `NoneKnown` is its own case rather than an empty list plus a flag: it is the input design §1.4
/// calls out, where Node serves `categories: []` and the page never renders, and the caller has to
/// treat it differently from "render these".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Galleries {
    /// The ids to render, in order, duplicates kept.
    Selected(Vec<String>),
    /// `GALLERIES` was set to something that named no gallery that exists.
    NoneKnown,
}

impl Galleries {
    /// The ids, or nothing when none was recognised.
    #[must_use]
    pub fn ids(&self) -> &[String] {
        match self {
            Self::Selected(ids) => ids,
            Self::NoneKnown => &[],
        }
    }

    /// True in the blank-page case.
    #[must_use]
    pub fn none_known(&self) -> bool {
        matches!(self, Self::NoneKnown)
    }
}

/// One gallery's `GALLERY_<ID>_TITLE` and `GALLERY_<ID>_TAGLINE`, when either is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalleryOverride {
    /// Replaces the gallery's title from `defaults.json`.
    pub title: Option<String>,
    /// Replaces the gallery's tagline from `defaults.json`.
    pub tagline: Option<String>,
}

/// The whole configuration of one site.
#[derive(Debug, Clone)]
pub struct Config {
    /// `PORT`.
    pub port: u16,
    /// `PHOTOS_DIR`, resolved against the working directory.
    pub photos_dir: PathBuf,
    /// `CONFIG_DIR`, resolved against the working directory.
    pub config_dir: PathBuf,
    /// `CACHE_DIR`, resolved against the working directory.
    pub cache_dir: PathBuf,
    /// `SITE_NAME`.
    pub site_name: String,
    /// `SITE_SLOGAN`.
    pub site_slogan: String,
    /// `ABOUT_BIO`.
    pub about_bio: String,
    /// `ABOUT_LOCATION`, or `ABOUT_CITY, ABOUT_COUNTRY` when it is unset.
    pub about_location: String,
    /// `ABOUT_PHOTO`, a path inside the photos folder; empty when unset.
    pub about_photo: String,
    /// `GALLERIES`, already split, trimmed, lowercased and filtered to known ids, with the order
    /// and any duplicates kept.
    pub galleries: Galleries,
    /// `GALLERIES` as it was read, trimmed — kept only so a warning can quote it.
    pub galleries_raw: String,
    /// Per-gallery title and tagline overrides, keyed by gallery id.
    pub gallery_overrides: Vec<(String, GalleryOverride)>,
    /// `SOCIAL_<TYPE>` as read, one entry per [`SOCIAL_TYPES`] member, in that order.
    pub socials: Vec<(String, String)>,
    /// `SHOW_PLACEHOLDERS`.
    pub show_placeholders: bool,
    /// `MARK_PLACEHOLDERS`.
    pub mark_placeholders: bool,
    /// `CONTACT_TO`.
    pub contact_to: String,
    /// The mail settings.
    pub mail: Mail,
    /// `TRUST_PROXY`, in its own dialect: the raw value must be exactly `true`.
    pub trust_proxy: bool,
}

impl Config {
    /// Resolves every setting. `known_galleries` are the ids `defaults.json` defines, which is
    /// what `GALLERIES` is filtered against and what the per-gallery overrides are looked up for.
    #[must_use]
    pub fn from_env(env: &Env, known_galleries: &[&str]) -> Self {
        let default_ids = known_galleries.join(",");
        let galleries_raw = env.get("GALLERIES", &default_ids).to_owned();
        let requested: Vec<String> = galleries_raw
            .split(',')
            .map(|s| crate::jsenv::js_trim(s).to_lowercase())
            .filter(|id| known_galleries.contains(&id.as_str()))
            .collect();

        let gallery_overrides = known_galleries
            .iter()
            .map(|id| {
                let key = id.to_uppercase();
                (
                    (*id).to_owned(),
                    GalleryOverride {
                        title: non_empty(env.get_or_empty(&format!("GALLERY_{key}_TITLE"))),
                        tagline: non_empty(env.get_or_empty(&format!("GALLERY_{key}_TAGLINE"))),
                    },
                )
            })
            .collect();

        let about_location = {
            let explicit = env.get_or_empty("ABOUT_LOCATION");
            if explicit.is_empty() {
                [
                    env.get_or_empty("ABOUT_CITY"),
                    env.get_or_empty("ABOUT_COUNTRY"),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
            } else {
                explicit.to_owned()
            }
        };

        Self {
            port: crate::parse_port(env.raw("PORT")),
            photos_dir: resolve(env.get("PHOTOS_DIR", "./photos")),
            config_dir: resolve(env.get("CONFIG_DIR", "./config")),
            cache_dir: resolve(env.get("CACHE_DIR", "./.cache")),
            site_name: env.get("SITE_NAME", "[Your Name]").to_owned(),
            site_slogan: env.get_or_empty("SITE_SLOGAN").to_owned(),
            about_bio: env.get("ABOUT_BIO", DEFAULT_BIO).to_owned(),
            about_location,
            about_photo: env.get_or_empty("ABOUT_PHOTO").to_owned(),
            galleries: if requested.is_empty() {
                Galleries::NoneKnown
            } else {
                Galleries::Selected(requested)
            },
            galleries_raw,
            gallery_overrides,
            socials: SOCIAL_TYPES
                .iter()
                .map(|kind| {
                    (
                        (*kind).to_owned(),
                        env.get_or_empty(&format!("SOCIAL_{}", kind.to_uppercase()))
                            .to_owned(),
                    )
                })
                .collect(),
            show_placeholders: env.flag("SHOW_PLACEHOLDERS", true),
            mark_placeholders: env.flag("MARK_PLACEHOLDERS", true),
            contact_to: env.get_or_empty("CONTACT_TO").to_owned(),
            mail: Mail {
                user: env.get_or_empty("GMAIL_USER").to_owned(),
                password: strip_js_space(env.get_or_empty("GMAIL_APP_PASSWORD")),
                host: env.get("SMTP_HOST", "smtp.gmail.com").to_owned(),
                port: env
                    .get("SMTP_PORT", "465")
                    .parse()
                    .unwrap_or(DEFAULT_SMTP_PORT),
                secure: env.secure_dialect("SMTP_SECURE"),
            },
            trust_proxy: env.exact_true_dialect("TRUST_PROXY"),
        }
    }

    /// `SOCIAL_<TYPE>` for one social type, before validation; empty when unset.
    #[must_use]
    pub fn social(&self, kind: &str) -> &str {
        self.socials
            .iter()
            .find(|(k, _)| k == kind)
            .map_or("", |(_, raw)| raw.as_str())
    }

    /// What a warning should quote when `GALLERIES` named nothing that exists.
    #[must_use]
    pub fn galleries_raw_display(&self) -> String {
        self.galleries_raw.clone()
    }

    /// The override for one gallery id, if any variable set one.
    #[must_use]
    pub fn gallery_override(&self, id: &str) -> Option<&GalleryOverride> {
        self.gallery_overrides
            .iter()
            .find(|(gid, _)| gid == id)
            .map(|(_, o)| o)
    }

    /// `$CONFIG_DIR/content.json`, the override design §5.1 replaced `content.js` with.
    #[must_use]
    pub fn content_json(&self) -> PathBuf {
        self.config_dir.join("content.json")
    }

    /// `$CONFIG_DIR/content.js`, which is no longer read and only warned about.
    #[must_use]
    pub fn legacy_content_js(&self) -> PathBuf {
        self.config_dir.join("content.js")
    }
}

/// `ABOUT_BIO`'s default, character for character as `server.js` writes it.
pub const DEFAULT_BIO: &str = "[A two or three sentence biography. Where you are based, what you shoot, and what draws you to it.]";

/// Used when `SMTP_PORT` will not parse. Node produces `NaN` there and fails to connect at all;
/// falling back to the default and logging is the one deliberate difference, matching how `PORT`
/// already behaves in this crate.
const DEFAULT_SMTP_PORT: u16 = 465;

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

fn resolve(p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    }
}

/// A social link, validated the way `server.js` validates it.
///
/// `email` strips one leading `mailto:` (case-insensitively), checks the address against the
/// contact form's own pattern and re-emits `mailto:<addr>`. Every other type must parse as a URL
/// whose scheme is `http` or `https`, and the serialised form is the parsed URL, not the input —
/// `instagram.com/x` is dropped, and `HTTPS://Example.COM` becomes `https://example.com/`.
#[must_use]
pub fn social_url(kind: &str, raw: &str) -> Option<String> {
    if kind == "email" {
        let addr = strip_mailto(raw);
        return is_email(addr).then(|| format!("mailto:{addr}"));
    }
    let url = url::Url::parse(raw).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

fn strip_mailto(raw: &str) -> &str {
    if raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("mailto:") {
        &raw[7..]
    } else {
        raw
    }
}

/// `/^[^\s@<>()",;]+@[^\s@<>()",;]+\.[^\s@<>()",;]+$/`, without a regex engine.
///
/// The class excludes whitespace, `@` and `<>()",;` — but not `.`, so the pattern means: no
/// forbidden character anywhere, exactly one `@`, a non-empty local part, and a domain holding at
/// least one `.` with something either side of it.
#[must_use]
pub fn is_email(addr: &str) -> bool {
    let forbidden = |c: char| {
        crate::jsenv::is_js_space(c) || matches!(c, '@' | '<' | '>' | '(' | ')' | '"' | ',' | ';')
    };
    let mut parts = addr.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if local.is_empty() || domain.is_empty() {
        return false;
    }
    // The `@` itself is the separator; the class forbids it only *within* each part.
    if local.chars().chain(domain.chars()).any(forbidden) {
        return false;
    }
    domain
        .char_indices()
        .any(|(i, c)| c == '.' && i > 0 && i + c.len_utf8() < domain.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: [&str; 6] = ["featured", "fauna", "people", "landscape", "urban", "film"];

    fn config(pairs: &[(&str, &str)]) -> Config {
        let mut env = Env::empty();
        for (k, v) in pairs {
            env.set(k, *v);
        }
        Config::from_env(&env, &KNOWN)
    }

    /// Checklist item 5.
    #[test]
    fn galleries_keep_their_order_and_duplicates_and_drop_unknown_ids() {
        let c = config(&[("GALLERIES", " FILM , urban,film, nope ,,FAUNA ")]);
        assert_eq!(c.galleries.ids(), ["film", "urban", "film", "fauna"]);
        assert!(!c.galleries.none_known());

        assert_eq!(
            config(&[]).galleries.ids(),
            KNOWN,
            "unset means every gallery"
        );
        assert_eq!(
            config(&[("GALLERIES", "   ")]).galleries.ids(),
            KNOWN,
            "a blank value is an unset value"
        );
    }

    /// Checklist item 13: the input that gives Node a blank page is recognised here.
    #[test]
    fn galleries_naming_nothing_known_is_flagged() {
        let c = config(&[("GALLERIES", "nope,also-nope")]);
        assert_eq!(c.galleries.ids(), Vec::<String>::new());
        assert!(c.galleries.none_known());
        assert!(!config(&[("GALLERIES", "film")]).galleries.none_known());
    }

    /// Checklist item 6.
    #[test]
    fn per_gallery_title_and_tagline_override() {
        let c = config(&[
            ("GALLERY_FAUNA_TITLE", "  Wildlife  "),
            ("GALLERY_FILM_TAGLINE", "Grain and patience"),
            ("GALLERY_URBAN_TITLE", "   "),
        ]);
        let fauna = c.gallery_override("fauna").expect("fauna");
        assert_eq!(fauna.title.as_deref(), Some("Wildlife"));
        assert_eq!(fauna.tagline, None);
        assert_eq!(
            c.gallery_override("film").expect("film").tagline.as_deref(),
            Some("Grain and patience")
        );
        assert_eq!(
            c.gallery_override("urban").expect("urban").title,
            None,
            "a blank override is no override"
        );
        assert!(c.gallery_override("nope").is_none());
    }

    /// Checklist item 10.
    #[test]
    fn about_location_prefers_the_explicit_line() {
        assert_eq!(
            config(&[
                ("ABOUT_LOCATION", "Somewhere by the sea"),
                ("ABOUT_CITY", "London"),
                ("ABOUT_COUNTRY", "England"),
            ])
            .about_location,
            "Somewhere by the sea"
        );
        assert_eq!(
            config(&[("ABOUT_CITY", "London"), ("ABOUT_COUNTRY", "England")]).about_location,
            "London, England"
        );
        assert_eq!(config(&[("ABOUT_CITY", "London")]).about_location, "London");
        assert_eq!(
            config(&[("ABOUT_COUNTRY", "England")]).about_location,
            "England"
        );
        assert_eq!(config(&[]).about_location, "");
        assert_eq!(
            config(&[("ABOUT_LOCATION", "   "), ("ABOUT_CITY", "London")]).about_location,
            "London",
            "a blank ABOUT_LOCATION is unset, so city and country are used"
        );
    }

    /// Checklist item 4, through the configuration rather than the helper.
    #[test]
    fn mail_settings_are_parsed_in_their_own_dialects() {
        let c = config(&[
            ("GMAIL_APP_PASSWORD", " abcd efgh\tijkl\u{00a0}mnop "),
            ("SMTP_SECURE", "FALSE"),
            ("SMTP_PORT", "587"),
        ]);
        assert_eq!(c.mail.password, "abcdefghijklmnop");
        assert!(c.mail.secure);
        assert_eq!(c.mail.port, 587);
        assert_eq!(c.mail.host, "smtp.gmail.com");
        assert_eq!(config(&[("SMTP_PORT", "no")]).mail.port, 465);
        assert!(!config(&[("SMTP_SECURE", "false")]).mail.secure);
    }

    /// Checklist item 11.
    #[test]
    fn social_urls_are_validated_per_type() {
        let cases: [(&str, &str, Option<&str>); 18] = [
            (
                "instagram",
                "https://instagram.com/handle",
                Some("https://instagram.com/handle"),
            ),
            (
                "instagram",
                "http://example.com",
                Some("http://example.com/"),
            ),
            (
                "instagram",
                "HTTPS://Example.COM",
                Some("https://example.com/"),
            ),
            ("instagram", "instagram.com/handle", None),
            ("instagram", "//instagram.com/handle", None),
            ("instagram", "ftp://example.com/x", None),
            ("instagram", "javascript:alert(1)", None),
            ("instagram", "mailto:someone@example.com", None),
            ("instagram", "", None),
            (
                "x",
                "https://x.com/handle?a=1#b",
                Some("https://x.com/handle?a=1#b"),
            ),
            (
                "500px",
                "https://500px.com/p/handle",
                Some("https://500px.com/p/handle"),
            ),
            (
                "email",
                "someone@example.com",
                Some("mailto:someone@example.com"),
            ),
            (
                "email",
                "MAILTO:someone@example.com",
                Some("mailto:someone@example.com"),
            ),
            // Only the first `mailto:` is stripped and `:` is not a forbidden character, so the
            // second one ends up in the local part. Node does exactly this.
            (
                "email",
                "mailto:mailto:someone@example.com",
                Some("mailto:mailto:someone@example.com"),
            ),
            ("email", "someone@example", None),
            ("email", "someone@.com", None),
            ("email", "someone@example.", None),
            ("email", "two@@example.com", None),
        ];
        for (kind, raw, want) in cases {
            assert_eq!(social_url(kind, raw).as_deref(), want, "{kind} {raw:?}");
        }
    }

    #[test]
    fn the_email_pattern_matches_the_contact_form_regex() {
        for ok in [
            "a@b.c",
            "first.last@sub.example.co.uk",
            "a+b@example.com",
            "a@b.c.d",
        ] {
            assert!(is_email(ok), "{ok:?} should be accepted");
        }
        for bad in [
            "",
            "a@b",
            "@b.c",
            "a@",
            "a b@example.com",
            "a@exa mple.com",
            "a<b@example.com",
            "a@example.com;",
            "\"a\"@example.com",
            "a@example.com\n",
            "a@b.c\u{00a0}",
        ] {
            assert!(!is_email(bad), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn paths_fall_back_to_the_node_defaults() {
        let c = config(&[]);
        assert!(c.photos_dir.ends_with("photos"));
        assert!(c.config_dir.ends_with("config"));
        assert!(c.cache_dir.ends_with(".cache"));
        assert_eq!(c.content_json().file_name().expect("name"), "content.json");
        assert_eq!(
            c.legacy_content_js().file_name().expect("name"),
            "content.js"
        );
        let abs = config(&[("PHOTOS_DIR", "/srv/photos")]);
        assert_eq!(abs.photos_dir, Path::new("/srv/photos"));
    }
}
