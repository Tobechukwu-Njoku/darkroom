//! Registry of settings read by the server. The config tests check Rust lookups
//! against this list and `tests/docs_sync.rs` compares the documentation in both directions.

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
}

/// One setting.
#[derive(Debug, Clone, Copy)]
pub struct Var {
    /// The variable name. `GALLERY_<ID>_TITLE` stands for the whole family.
    pub name: &'static str,
    /// Its default, for the report in the README. Not asserted on: the files write defaults
    /// in different formats, and checking the names is what catches drift.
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

const PATH_VAR: &[(Place, &str)] = &[(
    Place::Unraid,
    "the template exposes it as a Path mount, whose Target is the container path",
)];

const GALLERY_FAMILY: &[(Place, &str)] = &[(
    Place::Unraid,
    "the name contains a gallery id, so users add it as an extra variable",
)];

/// Every setting the site has, in the order the README table lists them.
pub const VARS: &[Var] = &[
    Var {
        name: "SITE_NAME",
        default: "[Your Name]",
        exempt: &[],
    },
    Var {
        name: "PUBLIC_URL",
        default: "",
        exempt: &[],
    },
    Var {
        name: "SITE_SLOGAN",
        default: "",
        exempt: &[],
    },
    Var {
        name: "TYPOGRAPHY",
        default: "modern",
        exempt: &[],
    },
    Var {
        name: "THEME",
        default: "classic",
        exempt: &[],
    },
    Var {
        name: "BACKGROUND",
        default: "ambient",
        exempt: &[],
    },
    Var {
        name: "CORNER_RADIUS",
        default: "layout",
        exempt: &[],
    },
    Var {
        name: "GALLERY_SPACING",
        default: "layout",
        exempt: &[],
    },
    Var {
        name: "NAME_SIZE",
        default: "responsive",
        exempt: &[],
    },
    Var {
        name: "LOGO_SIZE",
        default: "48",
        exempt: &[],
    },
    Var {
        name: "WATERMARK_POSITION",
        default: "bottom-right",
        exempt: &[],
    },
    Var {
        name: "WATERMARK_SIZE",
        default: "20",
        exempt: &[],
    },
    Var {
        name: "WATERMARK_OPACITY",
        default: "65",
        exempt: &[],
    },
    Var {
        name: "PROTECT_ORIGINALS",
        default: "false",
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
        name: "HOME_PAGE",
        default: "gallery",
        exempt: &[],
    },
    Var {
        name: "MULTILINGUAL",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "SMART_LAYOUTS",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "PHOTO_ORDER",
        default: "filename",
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
        name: "DOWNLOADS",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "SHOW_EXIF",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "SHOW_PHOTO_CAPTIONS",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "SHOW_GALLERY_INTROS",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "MOBILE_PANORAMA",
        default: "false",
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
    Var {
        name: "HSTS_ENABLED",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "EARLY_HINTS",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "RESOURCE_PROFILE",
        default: "balanced",
        exempt: &[],
    },
    Var {
        name: "JXL_OUTPUT",
        default: "false",
        exempt: &[],
    },
    Var {
        name: "ENCODE_CONCURRENCY",
        default: "profile",
        exempt: &[],
    },
    Var {
        name: "TRUST_PROXY_HOPS",
        default: "1",
        exempt: &[],
    },
    Var {
        name: "TRUSTED_PROXIES",
        default: "loopback, RFC 1918, fc00::/7",
        exempt: &[],
    },
    Var {
        name: "PUID",
        default: "",
        exempt: &[],
    },
    Var {
        name: "PGID",
        default: "",
        exempt: &[],
    },
];

/// All-caps words that appear in the documentation and are not settings, so the readers that scan
/// for variable-shaped tokens do not report them as undocumented.
pub const NOT_SETTINGS: &[&str] = &[
    "HEIC", "HEIF", "HEVC", "JPEG", "PNG", "WEBP", "AVIF", "GIF", "SVG", "HTML", "JSON", "HTTP",
    "HTTPS", "MIT", "GPS", "URL", "URLS", "CSS", "GHCR", "SMTP", "TLS", "UTF", "CSP", "DOM", "CPU",
    "RAM",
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

    #[test]
    fn every_variable_the_config_reads_is_listed() {
        let mut env = crate::jsenv::Env::checking_registry();
        env.set("SITE_NAME", "Registry test");
        let config =
            crate::config::Config::from_env(&env, &["featured", "film"]).expect("valid config");
        assert_eq!(config.site_name, "Registry test");
    }

    #[test]
    #[should_panic(expected = "SITE_NANE is read by Rust but missing from the settings registry")]
    fn misspelled_setting_lookup_fails_registry_check() {
        let env = crate::jsenv::Env::checking_registry();
        let _ = env.get("SITE_NANE", "[Your Name]");
    }
}
