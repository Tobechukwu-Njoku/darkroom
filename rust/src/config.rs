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

/// Contact form delivery settings.
#[derive(Clone, PartialEq, Eq)]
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

impl std::fmt::Debug for Mail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mail").finish_non_exhaustive()
    }
}

/// Which galleries to render.
///
/// `NoneKnown` is its own case rather than an empty list plus a flag: it is the input design §1.4
/// calls out, where Node serves `categories: []` and the page never renders, and the caller has to
/// treat it differently from "render these".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Galleries {
    /// Publish top-level folders only when explicitly requested.
    Auto,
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
            Self::Auto | Self::NoneKnown => &[],
        }
    }

    /// True in the blank-page case.
    #[must_use]
    pub fn none_known(&self) -> bool {
        matches!(self, Self::NoneKnown)
    }
}

/// Order of photos discovered inside each gallery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhotoOrder {
    #[default]
    Filename,
    Newest,
    Oldest,
    DateTaken,
}

impl PhotoOrder {
    fn parse(raw: &str) -> Self {
        match raw {
            "newest" => Self::Newest,
            "oldest" => Self::Oldest,
            "date-taken" => Self::DateTaken,
            _ => Self::Filename,
        }
    }

    pub(crate) fn needs_date(self) -> bool {
        self == Self::DateTaken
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

/// Optional HTTP behavior. Both require an explicit opt-in.
#[derive(Clone, Copy, Debug)]
pub struct HttpOptions {
    pub hsts_enabled: bool,
    pub early_hints: bool,
}

/// Empty for a folder-only site. Only configuration can supply an authority.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PublicUrl(String);

impl PublicUrl {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        // A URL parser alone would repair backslashes, missing slashes,
        // dot segments and some malformed authorities. Require a bare origin.
        let (scheme, host) = raw.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        let host = host.strip_suffix('/').unwrap_or(host);
        if host.contains(['/', '\\', '@', '?', '#', '%'])
            || host.ends_with(':')
            || raw.contains(|c: char| c.is_whitespace() || c.is_control())
        {
            return None;
        }
        let url = url::Url::parse(raw).ok()?;
        if url.port() == Some(0) {
            return None;
        }
        if let url::Host::Domain(domain) = url.host()?
            && (domain.len() > 253
                || domain.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                }))
        {
            return None;
        }
        Some(Self(url.origin().ascii_serialization()))
    }

    pub(crate) fn configured(&self) -> bool {
        !self.0.is_empty()
    }

    /// Supply an encoded site path. Never resolve it as a URL reference,
    /// which could replace the configured origin.
    pub(crate) fn path(&self, path: &str) -> String {
        format!("{}/{}", self.0, path.trim_start_matches('/'))
    }
}

/// The whole configuration of one site.
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent site setting"
)]
pub struct Config {
    /// `PORT`.
    pub port: u16,
    /// `PHOTOS_DIR`, resolved against the working directory.
    pub photos_dir: PathBuf,
    pub(crate) photo_locale: Option<String>,
    /// `CONFIG_DIR`, resolved against the working directory.
    pub config_dir: PathBuf,
    /// `CACHE_DIR`, resolved against the working directory.
    pub cache_dir: PathBuf,
    /// Maximum number of low-priority image workers.
    pub encode_concurrency: usize,
    /// Generate additional lossless JPEG XL display copies.
    pub jxl_output: bool,
    /// `SITE_NAME`.
    pub site_name: String,
    pub(crate) public_url: PublicUrl,
    /// `SITE_SLOGAN`.
    pub site_slogan: String,
    pub(crate) appearance: crate::appearance::Appearance,
    /// `ABOUT_BIO`.
    pub about_bio: String,
    /// `ABOUT_LOCATION`, or `ABOUT_CITY, ABOUT_COUNTRY` when it is unset.
    pub about_location: String,
    /// `ABOUT_PHOTO`, a path inside the photos folder; empty when unset.
    pub about_photo: String,
    /// `GALLERIES`, either discovery or a filtered list in the requested order.
    pub galleries: Galleries,
    /// `HOME_PAGE=covers` opens a choice of galleries when there are several.
    pub home_covers: bool,
    /// Offer the five built-in interface languages.
    pub multilingual: bool,
    /// Only an explicit opt-in enables selections from downloads.json.
    pub downloads: bool,
    /// Choose layouts from the shapes of published folder photos.
    pub smart_layouts: bool,
    /// Trimmed `GALLERIES` for callers inspecting the diagnostic. Omit it from logs.
    pub galleries_raw: String,
    /// Per-gallery title and tagline overrides, keyed by gallery id.
    pub gallery_overrides: Vec<(String, GalleryOverride)>,
    /// `SOCIAL_<TYPE>` as read, one entry per [`SOCIAL_TYPES`] member, in that order.
    pub socials: Vec<(String, String)>,
    /// `SHOW_PLACEHOLDERS`.
    pub show_placeholders: bool,
    /// `MARK_PLACEHOLDERS`.
    pub mark_placeholders: bool,
    /// `PHOTO_ORDER` leaves explicitly listed photos in place.
    pub photo_order: PhotoOrder,
    /// Only an explicit `SHOW_EXIF=true` publishes camera settings.
    pub show_exif: bool,
    /// Publish embedded titles and descriptions only on explicit opt-in.
    pub show_photo_captions: bool,
    /// Only an explicit opt-in publishes gallery description files.
    pub show_gallery_intros: bool,
    /// Center-crop wide gallery previews on portrait phones.
    pub mobile_panorama: bool,
    /// `CONTACT_TO`.
    pub contact_to: String,
    /// The mail settings.
    pub mail: Mail,
    /// `TRUST_PROXY`, in its own dialect: the raw value must be exactly `true`.
    pub trust_proxy: bool,
    pub(crate) proxies: crate::contact::Proxies,
    pub http: HttpOptions,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").finish_non_exhaustive()
    }
}

impl Config {
    /// Resolves every setting. `known_galleries` are the ids `defaults.json` defines, which is
    /// what `GALLERIES` is filtered against and what the per-gallery overrides are looked up for.
    ///
    /// # Errors
    ///
    /// Returns an error if the SMTP port cannot be represented.
    pub fn from_env(env: &Env, known_galleries: &[&str]) -> Result<Self, InvalidSmtpPort> {
        Self::from_env_at(env, known_galleries, Path::new("."))
    }

    /// Resolves directory defaults against `app_root`. Explicit paths are relative to the
    /// working directory unless they are absolute.
    ///
    /// # Errors
    ///
    /// Returns an error if the SMTP port cannot be represented.
    pub fn from_env_at(
        env: &Env,
        known_galleries: &[&str],
        app_root: &Path,
    ) -> Result<Self, InvalidSmtpPort> {
        let default_ids = known_galleries.join(",");
        let galleries_raw = env.get("GALLERIES", &default_ids).to_owned();
        let requested: Vec<String> = galleries_raw
            .split(',')
            .map(|s| crate::jsenv::js_trim(s).to_lowercase())
            .filter(|id| known_galleries.contains(&id.as_str()))
            .collect();

        let gallery_overrides = known_galleries
            .iter()
            .map(|id| ((*id).to_owned(), GalleryOverride::from_env(env, id)))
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

        Ok(Self {
            port: crate::parse_port(env.raw("PORT")),
            photos_dir: photos_dir(env, app_root),
            photo_locale: env.process_locale().map(str::to_owned),
            config_dir: resolve_dir(env.get_or_empty("CONFIG_DIR"), app_root, "config"),
            cache_dir: resolve_dir(env.get_or_empty("CACHE_DIR"), app_root, ".cache"),
            jxl_output: env.exact_true_dialect("JXL_OUTPUT"),
            encode_concurrency: match env.get("ENCODE_CONCURRENCY", "profile") {
                "profile" => match env.get("RESOURCE_PROFILE", "balanced") {
                    "low-power" => 1,
                    "performance" => 4,
                    _ => 2,
                },
                value => value.parse::<isize>().unwrap_or(2).clamp(1, 8).unsigned_abs(),
            },
            site_name: env.get("SITE_NAME", "[Your Name]").to_owned(),
            public_url: match env.get_or_empty("PUBLIC_URL") {
                "" => PublicUrl::default(),
                raw => PublicUrl::parse(raw).unwrap_or_else(|| {
                    tracing::warn!("Ignoring PUBLIC_URL. Use an HTTP or HTTPS origin without a path, credentials, query or fragment.");
                    PublicUrl::default()
                }),
            },
            site_slogan: env.get_or_empty("SITE_SLOGAN").to_owned(),
            appearance: crate::appearance::Appearance::from_env(env),
            about_bio: env.get("ABOUT_BIO", DEFAULT_BIO).to_owned(),
            about_location,
            about_photo: env.get_or_empty("ABOUT_PHOTO").to_owned(),
            galleries: if galleries_raw.eq_ignore_ascii_case("auto") {
                Galleries::Auto
            } else if requested.is_empty() {
                Galleries::NoneKnown
            } else {
                Galleries::Selected(requested)
            },
            home_covers: env.get_or_empty("HOME_PAGE") == "covers",
            multilingual: env.exact_true_dialect("MULTILINGUAL"),
            downloads: env.exact_true_dialect("DOWNLOADS"),
            smart_layouts: env.exact_true_dialect("SMART_LAYOUTS"),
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
            photo_order: PhotoOrder::parse(env.get_or_empty("PHOTO_ORDER")),
            show_exif: env.exact_true_dialect("SHOW_EXIF"),
            show_photo_captions: env.exact_true_dialect("SHOW_PHOTO_CAPTIONS"),
            show_gallery_intros: env.exact_true_dialect("SHOW_GALLERY_INTROS"),
            mobile_panorama: env.exact_true_dialect("MOBILE_PANORAMA"),
            contact_to: env.get_or_empty("CONTACT_TO").to_owned(),
            mail: Mail {
                user: env.get_or_empty("GMAIL_USER").to_owned(),
                password: strip_js_space(env.get_or_empty("GMAIL_APP_PASSWORD")),
                host: env.get("SMTP_HOST", "smtp.gmail.com").to_owned(),
                port: smtp_port(env.get("SMTP_PORT", "465"))?,
                secure: env.secure_dialect("SMTP_SECURE"),
            },
            trust_proxy: env.exact_true_dialect("TRUST_PROXY"),
            proxies: crate::contact::Proxies::from_env(env),
            http: HttpOptions {
                hsts_enabled: env.exact_true_dialect("HSTS_ENABLED"),
                early_hints: env.exact_true_dialect("EARLY_HINTS"),
            },
        })
    }

    /// `SOCIAL_<TYPE>` for one social type, before validation; empty when unset.
    #[must_use]
    pub fn social(&self, kind: &str) -> &str {
        self.socials
            .iter()
            .find(|(k, _)| k == kind)
            .map_or("", |(_, raw)| raw.as_str())
    }

    /// The original selection when `GALLERIES` named nothing that exists.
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

/// `SMTP_PORT` cannot be used as a socket port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSmtpPort;

impl std::fmt::Display for InvalidSmtpPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SMTP_PORT must be an integer from 0 through 65535. For Gmail use 465 with SMTP_SECURE=true.")
    }
}

impl std::error::Error for InvalidSmtpPort {}

pub(crate) fn smtp_port(value: &str) -> Result<u16, InvalidSmtpPort> {
    let lower = value.to_ascii_lowercase();
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = lower.strip_prefix(prefix) {
            if digits.starts_with('+') {
                return Err(InvalidSmtpPort);
            }
            return u16::from_str_radix(digits, radix).map_err(|_| InvalidSmtpPort);
        }
    }
    let number: f64 = value.parse().map_err(|_| InvalidSmtpPort)?;
    if !(0.0..=f64::from(u16::MAX)).contains(&number) || number.fract() != 0.0 {
        return Err(InvalidSmtpPort);
    }
    // Range and integrality were checked above, including rejection of NaN and infinity.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let port = number as u16;
    Ok(port)
}

impl GalleryOverride {
    fn from_env(env: &Env, id: &str) -> Self {
        let key = id.to_uppercase();
        Self {
            title: non_empty(env.get_or_empty(&format!("GALLERY_{key}_TITLE"))),
            tagline: non_empty(env.get_or_empty(&format!("GALLERY_{key}_TAGLINE"))),
        }
    }
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

pub(crate) fn photos_dir(env: &Env, app_root: &Path) -> PathBuf {
    resolve_dir(env.get_or_empty("PHOTOS_DIR"), app_root, "photos")
}

fn resolve_dir(explicit: &str, app_root: &Path, default: &str) -> PathBuf {
    let path = if explicit.is_empty() {
        app_root.join(default)
    } else {
        PathBuf::from(explicit)
    };
    crate::resolve_path(&path)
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
    matches!(url.scheme(), "http" | "https")
        .then(|| href_with_literal_path_carets(raw, &url).unwrap_or_else(|| url.to_string()))
}

fn href_with_literal_path_carets(raw: &str, url: &url::Url) -> Option<String> {
    use url::Position::{AfterPath, BeforePath};

    if !raw.contains('^') || !url.path().contains("%5E") {
        return None;
    }

    // Carry literal carets through the same path normalization, including dot segments.
    // The marker starts with a character it does not contain elsewhere, so copies cannot overlap.
    let marker = (0..=raw.len().saturating_add(url.path().len()))
        .map(|index| format!("~darkroom-caret-{index}_"))
        .find(|marker| !raw.contains(marker.as_str()) && !url.path().contains(marker.as_str()))?;
    let auxiliary_url = url::Url::parse(&raw.replace('^', &marker)).ok()?;
    let path = auxiliary_url.path();
    if !path.contains(&marker) || path.replace(&marker, "%5E") != url.path() {
        return None;
    }

    // Splice only the path from the auxiliary parse. The original validated URL supplies
    // the authority, query and fragment, and existing path escapes keep their original case.
    Some(format!(
        "{}{}{}",
        &url[..BeforePath],
        path.replace(&marker, "^"),
        &url[AfterPath..],
    ))
}

fn strip_mailto(raw: &str) -> &str {
    const PREFIX: &str = "mailto:";
    if raw
        .get(..PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
    {
        &raw[PREFIX.len()..]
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

    #[test]
    fn public_url_accepts_only_http_origins() {
        for (raw, expected) in [
            (" HTTPS://EXAMPLE.ORG:443/ ", "https://example.org"),
            ("http://[::1]:8080", "http://[::1]:8080"),
            ("https://café.example", "https://xn--caf-dma.example"),
        ] {
            let url = config(&[("PUBLIC_URL", raw)]).public_url;
            assert!(url.configured());
            assert_eq!(url.path("//gallery"), format!("{expected}/gallery"));
        }
        for raw in [
            "",
            "//example.org",
            "https:example.org",
            "https:other.example://example.org",
            "ftp://example.org",
            "https://@",
            "http://user:pass@example.org",
            "https://@example.org",
            "https://example.org/.",
            "https://example.org/../",
            "https://example.org/path",
            "https://example.org?",
            "https://example.org/#",
            "https://example.org\\",
            "https://exa\nmple.org",
            "https://e%78ample.org",
            "http://example.org:0",
            "https://example.org:99999",
            "https://foo..bar",
            "https://<bad>",
        ] {
            let url = config(&[("PUBLIC_URL", raw)]).public_url;
            assert!(!url.configured(), "{raw:?}");
            assert_eq!(url.path("gallery"), "/gallery");
        }
    }

    #[test]
    fn jxl_output_requires_an_explicit_opt_in() {
        assert!(!config(&[]).jxl_output);
        for value in ["", "false", "1", "TRUE", "true ", "false|true"] {
            assert!(!config(&[("JXL_OUTPUT", value)]).jxl_output);
        }
        assert!(config(&[("JXL_OUTPUT", "true")]).jxl_output);
    }

    #[test]
    fn exif_requires_an_explicit_opt_in() {
        assert!(!config(&[]).show_exif);
        for value in ["", "false", "1", "TRUE", "true ", "typo"] {
            assert!(!config(&[("SHOW_EXIF", value)]).show_exif);
        }
        assert!(config(&[("SHOW_EXIF", "true")]).show_exif);
    }

    #[test]
    fn captions_require_a_separate_explicit_opt_in() {
        assert!(!config(&[("SHOW_EXIF", "true")]).show_photo_captions);
        for value in ["", "false", "1", "TRUE", "true ", "false|true"] {
            assert!(!config(&[("SHOW_PHOTO_CAPTIONS", value)]).show_photo_captions);
        }
        let enabled = config(&[("SHOW_PHOTO_CAPTIONS", "true")]);
        assert!(enabled.show_photo_captions);
        assert!(!enabled.show_exif);
    }

    #[test]
    fn gallery_intros_require_a_separate_explicit_opt_in() {
        assert!(!config(&[]).show_gallery_intros);
        assert!(!config(&[("SHOW_PHOTO_CAPTIONS", "true")]).show_gallery_intros);
        for value in ["", "false", "1", "TRUE", "true ", "false|true"] {
            assert!(!config(&[("SHOW_GALLERY_INTROS", value)]).show_gallery_intros);
        }
        assert!(config(&[("SHOW_GALLERY_INTROS", "true")]).show_gallery_intros);
    }

    #[test]
    fn resource_profiles_and_worker_overrides() {
        for (profile, workers) in [
            ("balanced", 2),
            ("low-power", 1),
            ("performance", 4),
            ("unknown", 2),
            ("", 2),
        ] {
            let setting = ("RESOURCE_PROFILE", profile);
            assert_eq!(config(&[setting]).encode_concurrency, workers);
            for (value, expected) in [
                ("profile", workers),
                (" ", workers),
                ("2", 2),
                (" 5 ", 5),
                ("0", 1),
                ("9", 8),
                ("many", 2),
            ] {
                assert_eq!(
                    config(&[setting, ("ENCODE_CONCURRENCY", value)]).encode_concurrency,
                    expected,
                    "profile={profile}, override={value}"
                );
            }
        }
    }

    #[test]
    fn bounded_encoding() {
        assert_eq!(config(&[]).encode_concurrency, 2);
        for (value, workers) in [("0", 1), ("-1", 1), ("3", 3), ("999", 8), ("many", 2)] {
            assert_eq!(
                config(&[("ENCODE_CONCURRENCY", value)]).encode_concurrency,
                workers
            );
        }
    }

    fn config(pairs: &[(&str, &str)]) -> Config {
        let mut env = Env::empty();
        for (k, v) in pairs {
            env.set(k, *v);
        }
        Config::from_env(&env, &KNOWN).expect("valid config")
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

        assert!(!config(&[("SMTP_SECURE", "false")]).mail.secure);
    }

    #[test]
    fn smtp_port_accepts_javascript_number_forms_for_whole_ports() {
        for value in [
            "587",
            "587.0",
            "5.87e2",
            "+587",
            "0x24B",
            "0O1113",
            "0B1001001011",
        ] {
            assert_eq!(config(&[("SMTP_PORT", value)]).mail.port, 587, "{value}");
        }
        for value in ["0", "-0", "0e10"] {
            assert_eq!(config(&[("SMTP_PORT", value)]).mail.port, 0, "{value}");
        }
        assert_eq!(config(&[("SMTP_PORT", "65535")]).mail.port, u16::MAX);
        assert_eq!(config(&[("SMTP_PORT", " \t ")]).mail.port, 465);
        for value in [
            "no", "NaN", "Infinity", "-1", "587.5", "65536", "0x+24b", "0x", "0b2",
        ] {
            let mut env = Env::empty();
            env.set("SMTP_PORT", value);
            assert!(
                matches!(Config::from_env(&env, &KNOWN), Err(InvalidSmtpPort)),
                "{value}"
            );
        }
    }

    #[test]
    fn cache_default_uses_app_root_and_explicit_path_uses_cwd() {
        let root = tempfile::tempdir().expect("app root");
        let mut env = Env::empty();
        let defaults = Config::from_env_at(&env, &KNOWN, &root.path().join("missing/.."))
            .expect("valid config");
        assert_eq!(defaults.cache_dir, root.path().join(".cache"));

        env.set("CACHE_DIR", "missing/../custom-cache");
        let explicit = Config::from_env_at(&env, &KNOWN, root.path()).expect("valid config");
        assert_eq!(
            explicit.cache_dir,
            std::env::current_dir().expect("cwd").join("custom-cache")
        );
    }

    #[test]
    fn social_urls_preserve_only_literal_path_carets() {
        for (raw, expected) in [
            (
                "https://example.org/walk^2",
                Some("https://example.org/walk^2"),
            ),
            (
                "HTTPS://EXAMPLE.org:443/walk%5E2/%5e",
                Some("https://example.org/walk%5E2/%5e"),
            ),
            (
                "https://example.org/drop^/%2e%2E/keep^^/%5E^%5e?x=^%5E#^%5e",
                Some("https://example.org/keep^^/%5E^%5e?x=^%5E#^%5e"),
            ),
            (
                "https://example.org/drop^/..//%5E?q=^#^",
                Some("https://example.org//%5E?q=^#^"),
            ),
            (
                "https://example.org/~darkroom-caret-0_^^/%5E",
                Some("https://example.org/~darkroom-caret-0_^^/%5E"),
            ),
            (
                "https://u^:p^@EXAMPLE.org/a^?q=^#^",
                Some("https://u%5E:p%5E@example.org/a^?q=^#^"),
            ),
            (
                r" https:\example.org\drop^\..\keep^ ",
                Some("https://example.org/keep^"),
            ),
            ("https://exam^ple.org/a^", None),
            ("ftp://example.org/a^", None),
        ] {
            assert_eq!(social_url("x", raw).as_deref(), expected, "{raw:?}");
        }
    }

    /// Checklist item 11.
    #[test]
    fn social_urls_are_validated_per_type() {
        let cases = [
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
            ("email", "éééé@example.org", Some("mailto:éééé@example.org")),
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
