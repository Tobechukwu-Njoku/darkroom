//! The site content model. Offline golden tests preserve the legacy JSON.stringify(model, null, 2)
//! serialisation for the content-js command. Three things make that work:
//!
//! - the model is a [`serde_json::Value`] with `preserve_order`, so key order is insertion order
//!   exactly as JavaScript object literals give it;
//! - each category is the **value out of `defaults.json`**, with `title` and `tagline` replaced in
//!   place, because `{...def, title, tagline}` keeps a key's original position and the photo
//!   objects carry per-photo keys (`caption`, `full`, `isolate`, `feature`) in a fixed order;
//! - `serde_json::to_string_pretty` indents with two spaces and prints integers plainly, which is
//!   what `JSON.stringify(…, null, 2)` does for this model.
//!
//! The model has no photos in it for a gallery that has its own: the Node page replaces the
//! placeholders by scanning folders in the browser, and the rewrite replaces them while rendering.
//! `autoScanFolders` is kept in the JSON so the two serialisations match.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Map, Value, json};

use crate::config::{Config, Galleries, SOCIAL_TYPES, social_url};
use crate::photos::Photos;

/// `defaults.json`, embedded. The one copy both the galleries and their placeholder photos come
/// from, so a gallery renamed here needs no code change.
pub const DEFAULTS_JSON: &str = include_str!("../../defaults.json");

static DEFAULTS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(DEFAULTS_JSON).expect("defaults.json is embedded and must parse")
});

/// The gallery ids `defaults.json` defines, in its own order.
///
/// # Panics
///
/// Never in a built binary: `defaults.json` is embedded, and a shape without `categories[].id`
/// would fail every test in this module.
#[must_use]
pub fn default_gallery_ids() -> Vec<&'static str> {
    DEFAULTS["categories"]
        .as_array()
        .expect("defaults.json categories")
        .iter()
        .map(|c| c["id"].as_str().expect("gallery id"))
        .collect()
}

/// Something worth saying out loud at startup. Returned rather than logged so a test can count
/// them — checklist item 16 asks for *exactly one* warning, which a log line cannot assert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    /// `GALLERIES` named no gallery that exists, so every gallery is shown instead. Node emits
    /// `categories: []` here and the page goes blank; this is the fix for checklist item 13.
    NoKnownGalleries(String),
    /// Nothing has photos and `SHOW_PLACEHOLDERS` is off, so placeholders are shown anyway.
    AllGalleriesEmpty,
    /// A `content.js` is still mounted. Warn once, naming only the file, and ignore it.
    LegacyContentJs(String),
    /// `$CONFIG_DIR/content.json` replaced part of the model.
    ContentJsonApplied(String),
}

impl Diagnostic {
    /// Whether this is a warning or merely worth recording. Checklist item 16 counts `WARN`
    /// lines, so an override that was *used as intended* must not be one.
    #[must_use]
    pub fn is_warning(&self) -> bool {
        !matches!(self, Self::ContentJsonApplied(_))
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKnownGalleries(_) => f.write_str(
                "GALLERIES names no gallery that exists. Showing all galleries. Use gallery IDs such as featured or clear GALLERIES."
            ),
            Self::AllGalleriesEmpty => f.write_str(
                "No photos found and SHOW_PLACEHOLDERS is off. Showing placeholders. In the Photos folder (Unraid Path 01 → /photos), put photos in gallery subfolders named after the enabled IDs in GALLERIES.",
            ),
            Self::LegacyContentJs(_) => f.write_str(
                "content.js is no longer read. Convert it to content.json in the Config folder (see README)."
            ),
            Self::ContentJsonApplied(_) => f.write_str("content.json overrides the generated content"),
        }
    }
}

/// Why the server refuses to start.
#[derive(Debug)]
pub enum ContentError {
    /// `content.json` could not be read.
    Unreadable {
        /// The file.
        path: String,
        /// The I/O error.
        source: std::io::Error,
    },
    /// `content.json` is not valid JSON.
    Malformed {
        /// The file.
        path: String,
        /// The parse error, with its line and column.
        source: serde_json::Error,
    },
    /// `content.json` parsed, but its top level is not an object.
    NotAnObject {
        /// The file.
        path: String,
    },
    /// The merged model has a field the renderer cannot consume.
    InvalidField {
        /// The file.
        path: String,
        /// The field's path within the model.
        field: String,
        /// The required type or shape.
        expected: &'static str,
    },
}

impl std::fmt::Display for ContentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable { source, .. } => write!(
                f,
                "cannot read content.json: {source}. Map a folder to CONFIG_DIR (Unraid Path 03: Config → /config). Check that the app user can open the folder and read the file."
            ),
            Self::Malformed { source, .. } => write!(
                f,
                "content.json is not valid JSON. Check the syntax near line {}, column {} in the Config folder.",
                source.line(),
                source.column()
            ),
            Self::InvalidField {
                field, expected, ..
            } => {
                write!(f, "content.json: {field} must be {expected}")
            }
            Self::NotAnObject { .. } => {
                f.write_str("content.json must hold a JSON object. Start with { and end with }.")
            }
        }
    }
}

impl std::error::Error for ContentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable { source, .. } => Some(source),
            Self::Malformed { source, .. } => Some(source),
            Self::NotAnObject { .. } | Self::InvalidField { .. } => None,
        }
    }
}

/// The content model and whatever the server should say about how it was built.
#[derive(Debug, Clone)]
pub struct Content {
    /// The model itself.
    pub model: Value,
    /// Warnings to log once, at startup.
    pub diagnostics: Vec<Diagnostic>,
    /// Only discovery can associate a generated URL with a different on-disk name.
    pub(crate) folders: HashMap<String, String>,
    /// A supplied categories list replaces every generated layout, even for built-in IDs.
    pub(crate) authored_categories: bool,
    /// Keep unpublished translations out of the legacy content-js export.
    pub(crate) translations: Value,
}

impl Content {
    /// `window.PORTFOLIO = <model>;\n` — the body `/content.js` serves today, which is what the
    /// CLI differ compares with Node. Rust never serves this as a route.
    ///
    /// # Panics
    ///
    /// Never: the model is built from values that serialise infallibly.
    #[must_use]
    pub fn to_content_js(&self) -> String {
        let json = serde_json::to_string_pretty(&self.model).expect("a JSON model serialises");
        format!("window.PORTFOLIO = {json};\n")
    }
}

/// Builds the model from the environment, then lets `$CONFIG_DIR/content.json` override it.
///
/// An unreadable override, invalid JSON or an invalid merged field stops the server.
/// Override keys replace generated values at the top level. Omitted keys keep their generated
/// values, so a file holding only `{"name": "…"}` is a rename.
///
/// # Errors
///
/// [`ContentError`] when `content.json` exists and cannot be used.
pub fn load(cfg: &Config, photos: &dyn Photos) -> Result<Content, ContentError> {
    let override_path = cfg.content_json();
    let bytes = match crate::read_optional(&override_path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(build(cfg, photos)),
        Err(source) => {
            return Err(ContentError::Unreadable {
                path: override_path.display().to_string(),
                source,
            });
        }
    };
    let path = override_path.display().to_string();
    let parsed: Value =
        serde_json::from_slice(&bytes).map_err(|source| ContentError::Malformed {
            path: path.clone(),
            source,
        })?;
    let invalid = |(field, expected)| ContentError::InvalidField {
        path: path.clone(),
        field,
        expected,
    };
    if cfg.multilingual {
        validate_translations(&parsed).map_err(invalid)?;
    }
    let Value::Object(mut fields) = parsed else {
        return Err(ContentError::NotAnObject { path });
    };
    let authored_categories = fields.contains_key("categories");
    let allow_discovery = !authored_categories
        && fields
            .get("autoScanFolders")
            .is_none_or(|flag| flag == true);
    let mut content = generate(cfg, photos, allow_discovery);
    content.translations = fields.shift_remove("translations").unwrap_or_default();
    content.authored_categories = authored_categories;
    let Value::Object(model) = &mut content.model else {
        unreachable!("the generated model is always an object")
    };
    model.extend(fields);
    validate_model(&content.model).map_err(invalid)?;
    content
        .diagnostics
        .push(Diagnostic::ContentJsonApplied(path));
    Ok(content)
}

type InvalidField = (String, &'static str);

fn require(
    valid: bool,
    field: impl Into<String>,
    expected: &'static str,
) -> Result<(), InvalidField> {
    if valid {
        Ok(())
    } else {
        Err((field.into(), expected))
    }
}

pub(crate) fn reserved_gallery_id(id: &str) -> bool {
    matches!(
        id,
        "about" | "contact" | "thanks" | "healthz" | "sitemap" | "images" | "api" | "assets"
    )
}

fn validate_model(model: &Value) -> Result<(), InvalidField> {
    for key in ["name", "slogan"] {
        require(model[key].is_string(), key, "a string")?;
    }
    for key in ["markPlaceholders", "autoScanFolders"] {
        require(model[key].is_boolean(), key, "a boolean")?;
    }

    let about = &model["about"];
    require(about.is_object(), "about", "an object")?;
    for key in ["photo", "bio"] {
        require(about[key].is_string(), format!("about.{key}"), "a string")?;
    }
    optional_strings(about, "about", &["location"])?;

    let contact = &model["contact"];
    require(contact.is_object(), "contact", "an object")?;
    optional_strings(contact, "contact", &["endpoint", "email"])?;

    let socials = model["socials"]
        .as_array()
        .ok_or_else(|| ("socials".to_owned(), "an array"))?;
    for (i, social) in socials.iter().enumerate() {
        let path = format!("socials[{i}]");
        require(social.is_object(), &path, "an object")?;
        require(
            social["type"].as_str().is_some_and(|kind| !kind.is_empty()),
            format!("{path}.type"),
            "a non-empty string",
        )?;
        require(social["url"].is_string(), format!("{path}.url"), "a string")?;
    }

    let categories = model["categories"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| ("categories".to_owned(), "a non-empty array"))?;
    let mut ids = std::collections::HashMap::new();
    for (i, category) in categories.iter().enumerate() {
        let path = format!("categories[{i}]");
        require(category.is_object(), &path, "an object")?;
        let id = category["id"].as_str().unwrap_or_default();
        require(
            !id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                && !reserved_gallery_id(id)
                && ids
                    .insert(id, category)
                    .is_none_or(|prior| prior == category),
            format!("{path}.id"),
            "a unique, non-reserved URL segment of letters, digits, hyphens or underscores",
        )?;
        for key in ["title", "layout"] {
            require(
                category[key].is_string(),
                format!("{path}.{key}"),
                "a string",
            )?;
        }
        optional_strings(category, &path, &["tagline", "description"])?;
        let photos = category["photos"]
            .as_array()
            .ok_or_else(|| (format!("{path}.photos"), "an array"))?;
        for (j, photo) in photos.iter().enumerate() {
            validate_photo(photo, &format!("{path}.photos[{j}]"))?;
        }
    }
    Ok(())
}

fn optional_strings(value: &Value, path: &str, keys: &[&str]) -> Result<(), InvalidField> {
    for &key in keys {
        if let Some(field) = value.get(key) {
            require(field.is_string(), format!("{path}.{key}"), "a string")?;
        }
    }
    Ok(())
}

// The keys of these maps are private settings, including unpublished filenames.
// Keep them out of diagnostics and never interpret them as paths.
fn validate_translations(model: &Value) -> Result<(), InvalidField> {
    fn entries<'a>(
        value: &'a Value,
        key: &str,
    ) -> Result<impl Iterator<Item = (&'a String, &'a Value)>, InvalidField> {
        let map = value
            .get(key)
            .map(|v| {
                v.as_object()
                    .ok_or_else(|| (format!("translations.{key}"), "an object"))
            })
            .transpose()?;
        Ok(map.into_iter().flat_map(Map::iter))
    }
    for (code, site) in entries(model, "translations")? {
        require(
            crate::language::LANGUAGES[1..]
                .iter()
                .any(|l| l.code == code)
                && site.is_object(),
            "translations",
            "an object with language objects keyed by fr, es, de or it",
        )?;
        optional_strings(site, "translations", &["name", "slogan"])?;
        if let Some(about) = site.get("about") {
            require(about.is_object(), "translations.about", "an object")?;
            optional_strings(about, "translations.about", &["bio", "location"])?;
        }
        for (id, gallery) in entries(site, "galleries")? {
            require(
                crate::appearance::valid_gallery_id(id) && gallery.is_object(),
                "translations.galleries",
                "an object keyed by gallery ID",
            )?;
            optional_strings(
                gallery,
                "translations.galleries",
                &["title", "tagline", "introduction", "description"],
            )?;
            for (file, photo) in entries(gallery, "photos")? {
                require(
                    crate::appearance::photo_name(file).is_ok() && photo.is_object(),
                    "translations.photos",
                    "an object keyed by photo filename",
                )?;
                optional_strings(
                    photo,
                    "translations.photos",
                    &["caption", "description", "alt"],
                )?;
            }
        }
    }
    Ok(())
}

fn validate_photo(photo: &Value, path: &str) -> Result<(), InvalidField> {
    require(photo.is_object(), path, "an object")?;
    require(photo["src"].is_string(), format!("{path}.src"), "a string")?;
    for key in ["w", "h"] {
        require(
            photo[key].as_f64().is_some_and(|dimension| dimension > 0.0),
            format!("{path}.{key}"),
            "a positive number",
        )?;
    }
    optional_strings(photo, path, &["alt", "caption", "description"])?;
    for key in ["placeholder", "full", "isolate", "feature"] {
        if let Some(flag) = photo.get(key) {
            require(flag.is_boolean(), format!("{path}.{key}"), "a boolean")?;
        }
    }
    Ok(())
}

/// The model `buildContent()` builds, with no override applied.
#[must_use]
pub fn build(cfg: &Config, photos: &dyn Photos) -> Content {
    generate(cfg, photos, true)
}

fn generate(cfg: &Config, photos: &dyn Photos, allow_discovery: bool) -> Content {
    let mut diagnostics = Vec::new();
    let known = default_gallery_ids();

    if cfg.galleries.none_known() {
        diagnostics.push(Diagnostic::NoKnownGalleries(cfg.galleries_raw_display()));
    }
    let ids = match &cfg.galleries {
        Galleries::Selected(ids) => ids.clone(),
        Galleries::Auto | Galleries::NoneKnown => known.into_iter().map(str::to_owned).collect(),
    };

    let by_id: Vec<(&str, &Value)> =
        DEFAULTS["categories"]
            .as_array()
            .map_or_else(Vec::new, |cats| {
                cats.iter()
                    .filter_map(|c| Some((c["id"].as_str()?, c)))
                    .collect()
            });

    let mut categories: Vec<Value> = ids
        .iter()
        .filter_map(|id| {
            let def = by_id.iter().find(|(known, _)| known == id)?.1;
            let mut category = def.clone();
            if let Value::Object(fields) = &mut category {
                let over = cfg.gallery_override(id);
                if let Some(title) = over.and_then(|o| o.title.clone()) {
                    fields.insert("title".to_owned(), Value::String(title));
                }
                if let Some(tagline) = over.and_then(|o| o.tagline.clone()) {
                    fields.insert("tagline".to_owned(), Value::String(tagline));
                }
            }
            Some(category)
        })
        .collect();

    let mut folders = HashMap::new();
    if allow_discovery && cfg.galleries == Galleries::Auto {
        folders = crate::photos::discover_galleries(photos, &mut categories);
    } else if !cfg.show_placeholders {
        let visible: Vec<_> = categories
            .iter()
            .filter(|c| {
                !photos
                    .images_in(c["id"].as_str().expect("built-in id"))
                    .is_empty()
            })
            .cloned()
            .collect();
        if visible.is_empty() {
            diagnostics.push(Diagnostic::AllGalleriesEmpty);
        } else {
            categories = visible;
        }
    }

    let mut about = Map::new();
    about.insert("photo".to_owned(), json!(about_photo(cfg, photos)));
    about.insert("bio".to_owned(), json!(cfg.about_bio));
    about.insert("location".to_owned(), json!(cfg.about_location));

    let socials: Vec<Value> = SOCIAL_TYPES
        .iter()
        .filter_map(|kind| {
            let raw = cfg.social(kind);
            let url = social_url(kind, raw)?;
            Some(json!({ "type": kind, "url": url }))
        })
        .collect();

    let mut model = Map::new();
    model.insert("name".to_owned(), json!(cfg.site_name));
    model.insert("slogan".to_owned(), json!(cfg.site_slogan));
    model.insert("about".to_owned(), Value::Object(about));
    model.insert("socials".to_owned(), Value::Array(socials));
    model.insert("contact".to_owned(), json!({ "endpoint": "api/contact" }));
    model.insert("markPlaceholders".to_owned(), json!(cfg.mark_placeholders));
    model.insert("autoScanFolders".to_owned(), json!(true));
    model.insert("categories".to_owned(), Value::Array(categories));

    Content {
        model: Value::Object(model),
        diagnostics,
        folders,
        authored_categories: false,
        translations: Value::Null,
    }
}

/// `ABOUT_PHOTO` → first image in `about/` → the local placeholder tile.
///
/// The path is encoded one segment at a time with `encodeURIComponent`, so a `/` stays a
/// separator and everything else in a file name — spaces, `#`, `?`, non-ASCII — is escaped.
fn about_photo(cfg: &Config, photos: &dyn Photos) -> String {
    let first_about = photos.images_in("about").first().cloned();
    let profile = if cfg.about_photo.is_empty() {
        first_about.map_or_else(String::new, |name| format!("about/{name}"))
    } else {
        cfg.about_photo.clone()
    };
    if profile.is_empty() {
        return crate::placeholders::PROFILE_TILE.to_owned();
    }
    let encoded: Vec<String> = profile.split('/').map(encode_uri_component).collect();
    format!("images/{}", encoded.join("/"))
}

/// `encodeURIComponent`: everything but `A-Za-z0-9-_.!~*'()` becomes `%XX`, per UTF-8 byte.
#[must_use]
pub fn encode_uri_component(s: &str) -> String {
    const UNRESERVED: &[u8] = b"-_.!~*'()";
    let mut out = String::with_capacity(s.len());
    for byte in s.as_bytes() {
        if byte.is_ascii_alphanumeric() || UNRESERVED.contains(byte) {
            out.push(char::from(*byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsenv::Env;
    use crate::photos::{FixedPhotos, NoPhotos};

    fn build_with(pairs: &[(&str, &str)], photos: &dyn Photos) -> Content {
        let mut env = Env::empty();
        for (k, v) in pairs {
            env.set(k, *v);
        }
        let cfg = Config::from_env(&env, &default_gallery_ids()).expect("valid config");
        build(&cfg, photos)
    }

    fn ids(content: &Content) -> Vec<String> {
        content.model["categories"]
            .as_array()
            .expect("categories")
            .iter()
            .map(|c| c["id"].as_str().expect("id").to_owned())
            .collect()
    }

    #[test]
    fn defaults_json_has_the_shape_the_model_depends_on() {
        assert_eq!(
            default_gallery_ids(),
            ["featured", "fauna", "people", "landscape", "urban", "film"]
        );
        let photos: Vec<&Value> = DEFAULTS["categories"]
            .as_array()
            .expect("categories")
            .iter()
            .flat_map(|c| c["photos"].as_array().expect("photos"))
            .collect();
        assert_eq!(photos.len(), 93, "93 placeholder photos (design §1.4)");
        for photo in photos {
            let src = photo["src"].as_str().expect("src");
            assert!(
                src.starts_with("assets/placeholders/"),
                "every placeholder is served from this origin: {src}"
            );
            assert!(photo["w"].is_u64() && photo["h"].is_u64());
        }
    }

    /// Checklist item 5, through the model.
    #[test]
    fn categories_follow_galleries() {
        let c = build_with(&[("GALLERIES", "film,urban,film")], &NoPhotos);
        assert_eq!(ids(&c), ["film", "urban", "film"]);
    }

    /// Checklist item 6, through the model.
    #[test]
    fn overrides_replace_title_and_tagline_in_place() {
        let c = build_with(
            &[("GALLERIES", "fauna"), ("GALLERY_FAUNA_TITLE", "Wildlife")],
            &NoPhotos,
        );
        let fauna = &c.model["categories"][0];
        assert_eq!(fauna["title"], json!("Wildlife"));
        assert_ne!(fauna["tagline"], json!(""), "the default tagline is kept");
        let keys: Vec<&String> = fauna.as_object().expect("object").keys().collect();
        assert_eq!(
            keys,
            ["id", "title", "tagline", "layout", "photos"],
            "key order is defaults.json's, which is what byte-identity needs"
        );
    }

    /// Checklist item 7.
    #[test]
    fn show_placeholders_hides_empty_galleries_until_none_are_left() {
        let some = FixedPhotos::default().with("film", &["01.jpg"]);
        let c = build_with(&[("SHOW_PLACEHOLDERS", "false")], &some);
        assert_eq!(ids(&c), ["film"]);
        assert_eq!(c.diagnostics, Vec::new());

        let none = build_with(&[("SHOW_PLACEHOLDERS", "off")], &NoPhotos);
        assert_eq!(ids(&none).len(), 6, "the fallback shows every gallery");
        assert_eq!(none.diagnostics, [Diagnostic::AllGalleriesEmpty]);
        let warning = none.diagnostics[0].to_string();
        assert!(warning.contains("Showing placeholders"));
        assert!(warning.contains("gallery subfolders"));

        let on = build_with(&[], &NoPhotos);
        assert_eq!(ids(&on).len(), 6);
        assert_eq!(on.diagnostics, Vec::new());
    }

    /// Checklist item 8.
    #[test]
    fn mark_placeholders_toggles_in_the_model() {
        assert_eq!(
            build_with(&[], &NoPhotos).model["markPlaceholders"],
            json!(true)
        );
        assert_eq!(
            build_with(&[("MARK_PLACEHOLDERS", "no")], &NoPhotos).model["markPlaceholders"],
            json!(false)
        );
    }

    /// Checklist item 9.
    #[test]
    fn about_photo_follows_its_fallback_chain() {
        let none = build_with(&[], &NoPhotos);
        assert_eq!(
            none.model["about"]["photo"],
            json!("assets/placeholders/tile-3.svg"),
            "the last fallback is a local tile, not picsum.photos"
        );

        let folder = FixedPhotos::default().with("about", &["02-me.jpg", "01-me.jpg"]);
        let first = build_with(&[], &folder);
        assert_eq!(
            first.model["about"]["photo"],
            json!("images/about/01-me.jpg")
        );

        let explicit = build_with(
            &[("ABOUT_PHOTO", " portraits/me and the sea.jpg ")],
            &folder,
        );
        assert_eq!(
            explicit.model["about"]["photo"],
            json!("images/portraits/me%20and%20the%20sea.jpg"),
            "ABOUT_PHOTO wins, and each segment is encoded on its own"
        );

        let unicode = build_with(&[("ABOUT_PHOTO", "été/a#b?c.jpg")], &NoPhotos);
        assert_eq!(
            unicode.model["about"]["photo"],
            json!("images/%C3%A9t%C3%A9/a%23b%3Fc.jpg")
        );
    }

    #[test]
    fn encode_uri_component_matches_the_javascript_one() {
        assert_eq!(
            encode_uri_component("a-b_c.d!e~f*g'h(i)"),
            "a-b_c.d!e~f*g'h(i)"
        );
        assert_eq!(encode_uri_component("a/b c"), "a%2Fb%20c");
        assert_eq!(encode_uri_component("é"), "%C3%A9");
        assert_eq!(
            encode_uri_component("#?&=+$,;:@[]"),
            "%23%3F%26%3D%2B%24%2C%3B%3A%40%5B%5D"
        );
    }

    /// Checklist item 11, through the model: order follows `SOCIAL_TYPES`, invalid links vanish.
    #[test]
    fn socials_are_filtered_and_ordered() {
        let c = build_with(
            &[
                ("SOCIAL_EMAIL", "mailto:someone@example.com"),
                ("SOCIAL_INSTAGRAM", "https://instagram.com/handle"),
                ("SOCIAL_X", "not a url"),
            ],
            &NoPhotos,
        );
        assert_eq!(
            c.model["socials"],
            json!([
                { "type": "instagram", "url": "https://instagram.com/handle" },
                { "type": "email", "url": "mailto:someone@example.com" }
            ])
        );
        assert_eq!(build_with(&[], &NoPhotos).model["socials"], json!([]));
    }

    /// Checklist item 13: the fix, and its warning.
    #[test]
    fn unknown_galleries_fall_back_instead_of_rendering_nothing() {
        let c = build_with(&[("GALLERIES", "nope")], &NoPhotos);
        assert_eq!(ids(&c).len(), 6);
        assert_eq!(
            c.diagnostics,
            [Diagnostic::NoKnownGalleries("nope".to_owned())]
        );
    }

    #[test]
    fn the_model_serialises_like_json_stringify() {
        let c = build_with(
            &[
                ("GALLERIES", "fauna"),
                ("SITE_NAME", "Ada \"Ada\" Lovelace"),
            ],
            &NoPhotos,
        );
        let js = c.to_content_js();
        assert!(
            js.starts_with("window.PORTFOLIO = {\n  \"name\": \"Ada \\\"Ada\\\" Lovelace\",\n")
        );
        assert!(js.ends_with("};\n"));
        assert!(
            js.contains("\n  \"socials\": [],\n"),
            "an empty array stays on one line"
        );
        assert!(js.contains("\n          \"src\": \"assets/placeholders/"));
    }
}
