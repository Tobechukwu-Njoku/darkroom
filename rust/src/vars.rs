//! The one list of settings, and where each of them has to be documented.
//!
//! Settings are described in four places that can drift apart: `.env.example`, the README table,
//! `unraid/Darkroom.xml` and the code. They have drifted — `MARK_PLACEHOLDERS`, `ABOUT_LOCATION`
//! and the three `SMTP_*` variables were missing from the Unraid template, and the template is
//! what an Unraid user fills the fields in from. This list is the authority, and
//! `tests/docs_sync.rs` fails when any of the four disagrees with it, in either direction: a
//! variable here that a file does not document, and a variable a file documents that is not here.
//!
//! Adding a setting therefore means adding it in five places, and the test says which one is
//! missing. That is the point: it was HANDOFF item 5 and a prose rule for months.

/// A place a setting is documented in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// `.env.example`, as an assignment; a commented-out assignment counts, because that is how
    /// the file offers alternatives.
    EnvExample,
    /// The settings table in `README.md`.
    Readme,
    /// `unraid/Darkroom.xml`, as a `Config` element's `Target`.
    Unraid,
    /// `server.js` or `mailer.js`, as `env('NAME')` or `process.env.NAME`.
    NodeCode,
}

/// One setting.
#[derive(Debug, Clone, Copy)]
pub struct Var {
    /// The variable name. `GALLERY_<ID>_TITLE` stands for the whole family.
    pub name: &'static str,
    /// Its default, for the report in the README. Not asserted on: the four files write defaults
    /// in four formats, and checking the names is what catches drift.
    pub default: &'static str,
    /// Places this variable is deliberately absent from, each with the reason. Anything not
    /// listed here is required.
    pub exempt: &'static [(Place, &'static str)],
}

impl Var {
    /// Whether this variable must appear in `place`.
    #[must_use]
    pub fn required_in(&self, place: Place) -> bool {
        !self.exempt.iter().any(|(p, _)| *p == place)
    }

    /// Why it is absent from `place`, when it is.
    #[must_use]
    pub fn reason(&self, place: Place) -> Option<&'static str> {
        self.exempt
            .iter()
            .find(|(p, _)| *p == place)
            .map(|(_, why)| *why)
    }
}

const PATH_VAR: &[(Place, &str)] = &[
    (
        Place::Readme,
        "a container path, not a setting: the README documents the /photos, /config and \
         /app/.cache mounts instead",
    ),
    (
        Place::Unraid,
        "the template exposes it as a Path mount, whose Target is the container path",
    ),
];

const GALLERY_FAMILY: &[(Place, &str)] = &[
    (
        Place::Unraid,
        "the name contains a gallery id, and an Unraid template cannot describe a family of \
         variables; users add it as an extra variable",
    ),
    (
        Place::NodeCode,
        "server.js builds the name with a template literal, so there is no literal to find",
    ),
];

const RUST_ONLY: &[(Place, &str)] = &[(
    Place::NodeCode,
    "added by the Rust server; the Node server never reads it",
)];

/// Every setting the site has, in the order the README table lists them.
pub const VARS: &[Var] = &[
    Var {
        name: "SITE_NAME",
        default: "[Your Name]",
        exempt: &[],
    },
    Var {
        name: "SITE_SLOGAN",
        default: "",
        exempt: &[],
    },
    Var {
        name: "ABOUT_BIO",
        default: "placeholder text",
        exempt: &[],
    },
    Var {
        name: "ABOUT_CITY",
        default: "",
        exempt: &[],
    },
    Var {
        name: "ABOUT_COUNTRY",
        default: "",
        exempt: &[],
    },
    Var {
        name: "ABOUT_LOCATION",
        default: "",
        exempt: &[],
    },
    Var {
        name: "ABOUT_PHOTO",
        default: "first image in about/",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_INSTAGRAM",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_X",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_FACEBOOK",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_LINKEDIN",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_BEHANCE",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_FLICKR",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_YOUTUBE",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_500PX",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_LINKTREE",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SOCIAL_EMAIL",
        default: "",
        exempt: &[],
    },
    Var {
        name: "GALLERIES",
        default: "featured,fauna,people,landscape,urban,film",
        exempt: &[],
    },
    Var {
        name: "GALLERY_<ID>_TITLE",
        default: "per gallery",
        exempt: GALLERY_FAMILY,
    },
    Var {
        name: "GALLERY_<ID>_TAGLINE",
        default: "per gallery",
        exempt: GALLERY_FAMILY,
    },
    Var {
        name: "SHOW_PLACEHOLDERS",
        default: "true",
        exempt: &[],
    },
    Var {
        name: "MARK_PLACEHOLDERS",
        default: "true",
        exempt: &[],
    },
    Var {
        name: "CONTACT_TO",
        default: "",
        exempt: &[],
    },
    Var {
        name: "GMAIL_USER",
        default: "",
        exempt: &[],
    },
    Var {
        name: "GMAIL_APP_PASSWORD",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SMTP_HOST",
        default: "smtp.gmail.com",
        exempt: &[],
    },
    Var {
        name: "SMTP_PORT",
        default: "465",
        exempt: &[],
    },
    Var {
        name: "SMTP_SECURE",
        default: "true",
        exempt: &[],
    },
    Var {
        name: "TRUST_PROXY",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "PORT",
        default: "8080",
        exempt: &[(
            Place::Unraid,
            "the template exposes it as a Port, whose Target is the container port",
        )],
    },
    Var {
        name: "PHOTOS_DIR",
        default: "./photos",
        exempt: PATH_VAR,
    },
    Var {
        name: "CONFIG_DIR",
        default: "./config",
        exempt: PATH_VAR,
    },
    Var {
        name: "CACHE_DIR",
        default: "./.cache",
        exempt: PATH_VAR,
    },
    // Added by the rewrite (design §1.4). Each is documented from this change on, so the four
    // sets never diverge again, and each is read by the change that gives it an effect.
    Var {
        name: "HSTS_ENABLED",
        default: "false",
        exempt: RUST_ONLY,
    },
    Var {
        name: "EARLY_HINTS",
        default: "false",
        exempt: RUST_ONLY,
    },
    Var {
        name: "ENCODE_CONCURRENCY",
        default: "2",
        exempt: RUST_ONLY,
    },
    Var {
        name: "TRUST_PROXY_HOPS",
        default: "1",
        exempt: RUST_ONLY,
    },
    Var {
        name: "TRUSTED_PROXIES",
        default: "loopback, RFC 1918, fc00::/7",
        exempt: RUST_ONLY,
    },
    Var {
        name: "PUID",
        default: "",
        exempt: RUST_ONLY,
    },
    Var {
        name: "PGID",
        default: "",
        exempt: RUST_ONLY,
    },
];

/// All-caps words that appear in the documentation and are not settings, so the readers that scan
/// for variable-shaped tokens do not report them as undocumented.
pub const NOT_SETTINGS: &[&str] = &[
    "JPEG", "PNG", "WEBP", "AVIF", "GIF", "SVG", "HTML", "JSON", "HTTP", "HTTPS", "MIT", "GPS",
    "URL", "URLS", "CSS", "GHCR", "SMTP", "TLS", "UTF", "CSP", "DOM", "CPU", "RAM",
];

/// Looks a name up, mapping a concrete `GALLERY_FAUNA_TITLE` onto its family.
#[must_use]
pub fn canonical(name: &str) -> &str {
    if name.starts_with("GALLERY_") {
        if name.ends_with("_TITLE") {
            return "GALLERY_<ID>_TITLE";
        }
        if name.ends_with("_TAGLINE") {
            return "GALLERY_<ID>_TAGLINE";
        }
    }
    name
}

/// The setting with this name, after canonicalisation.
#[must_use]
pub fn find(name: &str) -> Option<&'static Var> {
    let name = canonical(name);
    VARS.iter().find(|v| v.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_consistent_with_itself() {
        let mut seen = std::collections::BTreeSet::new();
        for var in VARS {
            assert!(seen.insert(var.name), "{} is listed twice", var.name);
            for (place, reason) in var.exempt {
                assert!(
                    !reason.is_empty(),
                    "{} is exempt from {place:?} with no reason",
                    var.name
                );
            }
        }
        assert!(find("GALLERY_FAUNA_TITLE").is_some());
        assert!(find("GALLERY_FILM_TAGLINE").is_some());
        assert_eq!(canonical("GALLERY_FAUNA_TITLE"), "GALLERY_<ID>_TITLE");
        assert_eq!(canonical("SITE_NAME"), "SITE_NAME");
        assert!(find("NOPE").is_none());
    }

    /// Every variable the configuration reads is in the list. The reverse direction — a variable
    /// in the list that nothing reads — cannot be checked from here, because the variables the
    /// rewrite adds are read by later changes; `tests/docs_sync.rs` checks the documentation side.
    #[test]
    fn every_variable_the_config_reads_is_listed() {
        for name in [
            "PORT",
            "PHOTOS_DIR",
            "CONFIG_DIR",
            "CACHE_DIR",
            "SITE_NAME",
            "SITE_SLOGAN",
            "ABOUT_BIO",
            "ABOUT_CITY",
            "ABOUT_COUNTRY",
            "ABOUT_LOCATION",
            "ABOUT_PHOTO",
            "GALLERIES",
            "SHOW_PLACEHOLDERS",
            "MARK_PLACEHOLDERS",
            "CONTACT_TO",
            "GMAIL_USER",
            "GMAIL_APP_PASSWORD",
            "SMTP_HOST",
            "SMTP_PORT",
            "SMTP_SECURE",
            "TRUST_PROXY",
        ] {
            assert!(find(name).is_some(), "{name} is read but not listed");
        }
        for kind in crate::config::SOCIAL_TYPES {
            let name = format!("SOCIAL_{}", kind.to_uppercase());
            assert!(find(&name).is_some(), "{name} is read but not listed");
        }
    }
}
