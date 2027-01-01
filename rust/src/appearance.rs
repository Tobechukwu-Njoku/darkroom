//! Appearance is a startup snapshot. Keep font hints, page rebuilds and form responses in sync.
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::File,
    io::{self, Read},
    ops::RangeInclusive,
    path::Path,
    sync::Arc,
};

use axum::body::Bytes;
use rustix::fs::{Mode, OFlags, open};
use serde::{Deserialize, Deserializer};

use crate::photos::{Position, Watermark};
use crate::{favicon, jsenv::Env, pages::asset_path, typography::Typography};

const MAX_JSON: u64 = 16 * 1024;
const RADIUS: RangeInclusive<u8> = 0..=32;
const SPACING: RangeInclusive<u8> = 4..=32;
const NAME: RangeInclusive<u8> = 16..=36;
const LOGO: RangeInclusive<u8> = 24..=80;
const MARK_SIZE: RangeInclusive<u8> = 5..=50;
const OPACITY: RangeInclusive<u8> = 1..=100;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(try_from = "serde_json::Value")]
enum Protection {
    Off,
    Marked,
    Unmarked,
}

impl TryFrom<serde_json::Value> for Protection {
    type Error = &'static str;

    fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
        match value {
            serde_json::Value::Bool(false) => Ok(Self::Off),
            serde_json::Value::Bool(true) => Ok(Self::Marked),
            serde_json::Value::String(s) if s == "unmarked" => Ok(Self::Unmarked),
            _ => Err("expected true, false or \"unmarked\""),
        }
    }
}

/// One startup policy for encoding, cache identity, public URLs and fallback.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Copies {
    #[default]
    Plain,
    Marked(Arc<Watermark>),
    Unmarked,
}

impl Copies {
    pub fn protected(&self) -> bool {
        match self {
            Self::Plain => false,
            Self::Marked(mark) => mark.protect,
            Self::Unmarked => true,
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Plain => None,
            Self::Marked(mark) => Some(&mark.id),
            Self::Unmarked => Some("unmarked-v1"),
        }
    }
}

/// Omission inherits the default. An explicit null is a type error.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Settings {
    #[serde(deserialize_with = "present")]
    typography: Option<String>,
    #[serde(deserialize_with = "present")]
    theme: Option<ThemeSetting>,
    #[serde(deserialize_with = "present")]
    background: Option<String>,
    #[serde(deserialize_with = "present")]
    corner_radius: Option<u8>,
    #[serde(deserialize_with = "present")]
    gallery_spacing: Option<u8>,
    #[serde(deserialize_with = "present")]
    name_size: Option<u8>,
    #[serde(deserialize_with = "present")]
    logo_size: Option<u8>,
    #[serde(deserialize_with = "present")]
    watermark_position: Option<String>,
    #[serde(deserialize_with = "present")]
    watermark_size: Option<u8>,
    #[serde(deserialize_with = "present")]
    watermark_opacity: Option<u8>,
    #[serde(deserialize_with = "present")]
    protect_originals: Option<Protection>,
    galleries: Vec<GallerySettings>,
    use_gallery_order: bool,
    photo_text: Vec<JsonObject<PhotoText>>,
}

// Derived structs also accept positional arrays. Require explicit field names
// for publishing settings and let Serde see duplicate keys in the original map.
pub(crate) struct JsonObject<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for JsonObject<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
        struct Object<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
            type Value = JsonObject<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object with named fields")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(JsonObject)
            }
        }
        d.deserialize_map(Object(std::marker::PhantomData))
    }
}

// Keep this separate from gallery ranks. Adding text must never move a gallery.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhotoText {
    pub gallery: String,
    pub file: String,
    #[serde(default, deserialize_with = "present")]
    caption: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "present")]
    alt: Option<String>,
    #[serde(default, deserialize_with = "present")]
    copyright: Option<String>,
}

impl PhotoText {
    fn fields(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("caption", &self.caption),
            ("description", &self.description),
            ("alt", &self.alt),
            ("copyright", &self.copyright),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value.as_deref()?)))
    }

    pub fn apply(&self, tile: &mut serde_json::Value) {
        for (key, value) in self.fields() {
            tile[key] = value.into();
        }
    }
}

pub(crate) type PhotoTexts = HashMap<String, HashMap<String, PhotoText>>;

fn photo_text(entries: Vec<JsonObject<PhotoText>>) -> io::Result<PhotoTexts> {
    let mut result = PhotoTexts::new();
    for JsonObject(entry) in entries {
        photo_name(&entry.file)?;
        if !valid_gallery_id(&entry.gallery)
            || entry.fields().next().is_none()
            || entry
                .fields()
                .any(|(_, value)| value.chars().any(|c| c.is_control() && c != '\n'))
            || result
                .entry(entry.gallery.clone())
                .or_default()
                .insert(entry.file.clone(), entry)
                .is_some()
        {
            return Err(invalid("invalid or duplicate photo text"));
        }
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GallerySettings {
    id: String,
    #[serde(default, deserialize_with = "present")]
    layout: Option<String>,
    #[serde(default, deserialize_with = "present")]
    cover: Option<String>,
    #[serde(default)]
    photo_order: Vec<String>,
    #[serde(default, deserialize_with = "focal_points")]
    focal_points: HashMap<String, [u8; 2]>,
}

#[derive(Clone, Debug)]
pub(crate) struct Gallery {
    pub layout: Option<String>,
    pub cover: Option<String>,
    pub photo_order: HashMap<String, usize>,
    pub focal_points: HashMap<String, [u8; 2]>,
    pub rank: usize,
}

pub(crate) fn photo_name(name: &str) -> io::Result<String> {
    if !crate::photos::is_image(name)
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err(invalid("use just the photo filename in gallery settings"));
    }
    // Match the canonical last segment supplied by discovery. Never open a file.
    Ok(crate::content::encode_uri_component(name))
}

// Read entries individually so duplicate filenames cannot silently overwrite a point.
fn focal_points<'de, D: Deserializer<'de>>(d: D) -> Result<HashMap<String, [u8; 2]>, D::Error> {
    use serde::de::{Error, MapAccess, Visitor};
    struct Points;
    impl<'de> Visitor<'de> for Points {
        type Value = HashMap<String, [u8; 2]>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("filenames mapped to horizontal and vertical percentages")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut points = HashMap::new();
            while let Some((name, [x, y])) = map.next_entry::<String, [u8; 2]>()? {
                let key = photo_name(&name).map_err(A::Error::custom)?;
                if x > 100 || y > 100 || points.insert(key, [x, y]).is_some() {
                    return Err(A::Error::custom("invalid or duplicate focal point"));
                }
            }
            Ok(points)
        }
    }
    d.deserialize_map(Points)
}

pub(crate) fn valid_gallery_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        && !crate::content::reserved_gallery_id(id)
}

fn galleries(entries: Vec<GallerySettings>) -> io::Result<HashMap<String, Gallery>> {
    let mut choices = HashMap::new();
    for (rank, entry) in entries.into_iter().enumerate() {
        let id = &entry.id;
        if !valid_gallery_id(id) || choices.contains_key(id) {
            return Err(invalid("use each gallery ID from the site map only once"));
        }
        if let Some(layout) = entry.layout.as_deref()
            && !matches!(
                layout,
                "featured" | "fauna" | "people" | "landscape" | "urban" | "film"
            )
        {
            return Err(invalid("unknown gallery layout"));
        }
        let mut photo_order = HashMap::new();
        for (index, name) in entry.photo_order.iter().enumerate() {
            if photo_order.insert(photo_name(name)?, index).is_some() {
                return Err(invalid("use each filename only once in a photo order"));
            }
        }
        choices.insert(
            entry.id,
            Gallery {
                rank,
                layout: entry.layout,
                cover: entry.cover.as_deref().map(photo_name).transpose()?,
                photo_order,
                focal_points: entry.focal_points,
            },
        );
    }
    Ok(choices)
}

const BACKGROUNDS: [&str; 8] = [
    "ambient",
    "still",
    "aurora",
    "starfield",
    "rain",
    "galaxy",
    "polysleek",
    "cloudy-storm",
];

fn background(name: &str) -> Option<&'static str> {
    BACKGROUNDS
        .into_iter()
        .find(|choice| choice.eq_ignore_ascii_case(name))
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum ThemeSetting {
    Name(String),
    Colours {
        background: String,
        glass: String,
        accent: String,
        text: String,
    },
}

impl ThemeSetting {
    fn validate(self) -> io::Result<Theme> {
        match self {
            Self::Name(name) => Theme::select(name.trim()).ok_or_else(|| {
                invalid("unknown theme. Choose classic, auto, ocean, forest or ember.")
            }),
            Self::Colours {
                background,
                glass,
                accent,
                text,
            } => {
                let parse = |s: &str| {
                    s.strip_prefix('#')
                        .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .ok_or_else(|| invalid("use #RRGGBB for each theme colour."))
                };
                Ok(Theme::Custom {
                    background: parse(&background)?,
                    glass: parse(&glass)?,
                    accent: parse(&accent)?,
                    text: parse(&text)?,
                })
            }
        }
    }
}

// Match Studio's displayColour. Keep the original values in the file, but
// constrain relative luminance on the dark gallery, including hand-edited JSON.
fn display_colour(rgb: u32, light: bool) -> String {
    let [_, r, g, b] = rgb.to_be_bytes();
    let linear = |c: u8| {
        let v = f64::from(c) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let y = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let adjust = |c: u8| {
        if light && y < 0.48 {
            192 + c / 4
        } else if !light && y > 0.04 {
            c / 5
        } else {
            c
        }
    };
    format!("#{:02x}{:02x}{:02x}", adjust(r), adjust(g), adjust(b))
}

#[derive(Clone, Copy, Debug, Default)]
enum Theme {
    #[default]
    Classic,
    Auto,
    Ocean,
    Forest,
    Ember,
    Custom {
        background: u32,
        glass: u32,
        accent: u32,
        text: u32,
    },
}

impl Theme {
    fn select(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "classic" => Some(Self::Classic),
            "auto" => Some(Self::Auto),
            "ocean" => Some(Self::Ocean),
            "forest" => Some(Self::Forest),
            "ember" => Some(Self::Ember),
            _ => None,
        }
    }

    fn palette(self, tint: Option<[u8; 3]>) -> Palette {
        match self {
            Self::Classic => Palette {
                background: "#060608".into(),
                css: String::new(),
            },
            Self::Auto => Palette::automatic(tint),
            Self::Ocean => Palette::new("#05111d", "#102637", "#a8ddff"),
            Self::Forest => Palette::new("#07130f", "#122b22", "#b3e6ca"),
            Self::Ember => Palette::new("#180d09", "#321e17", "#ffcca8"),
            Self::Custom {
                background,
                glass,
                accent,
                text,
            } => {
                let mut palette = Palette::new(
                    &display_colour(background, false),
                    &display_colour(glass, false),
                    &display_colour(accent, true),
                );
                let text = display_colour(text, true);
                writeln!(
                    palette.css,
                    ":root {{ --text: {text}; --text-2: #dadce5; }}\n.viewer {{ --bg: #060608; }}"
                )
                .expect("string");
                palette
            }
        }
    }
}

pub(crate) struct Palette {
    pub background: String,
    pub css: String,
}

impl Palette {
    fn new(background: &str, glass: &str, accent: &str) -> Self {
        Self {
            background: background.into(),
            css: format!(
                ":root {{ --bg: {background}; --accent: {accent}; --glass-bg: {glass}99; \
                 --header-bg: {glass}ed; --panel-bg: {glass}fa; --glow: {glass}; }}\n"
            ),
        }
    }

    fn automatic(tint: Option<[u8; 3]>) -> Self {
        let Some(rgb) = tint else {
            return Self::new("#060608", "#17171c", "#e0e0e5");
        };
        // Keep the cover's hue, but constrain each surface and the foreground
        // independently. Even the darkest accent clears the lightest glass.
        let shade = |base: u16, range: u16| {
            let [r, g, b] = rgb.map(|c| base + u16::from(c) * range / 255);
            format!("#{r:02x}{g:02x}{b:02x}")
        };
        let mut palette = Self::new(&shade(8, 16), &shade(20, 22), &shade(190, 48));
        palette.css.push_str(".viewer { --bg: #060608; }\n");
        palette
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Logo {
    pub path: String,
    pub bytes: Bytes,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Appearance {
    typography: Option<Typography>,
    theme: Option<Theme>,
    background: Option<&'static str>,
    corner_radius: Option<u8>,
    pub gallery_spacing: Option<u8>,
    name_size: Option<u8>,
    logo_size: Option<u8>,
    pub logo: Option<Logo>,
    watermark_position: Option<Position>,
    watermark_size: Option<u8>,
    watermark_opacity: Option<u8>,
    protect_originals: Option<Result<Protection, ()>>,
    watermark: Option<Arc<Watermark>>,
    pub galleries: HashMap<String, Gallery>,
    pub use_gallery_order: bool,
    pub photo_text: PhotoTexts,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

// Open the fixed entry once. Reject symlinks, avoid blocking on a FIFO, and
// bound reads on the descriptor even if a file grows during startup.
pub(crate) fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = match open(path, flags, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(invalid(&format!(
            "expected a regular file of at most {limit} bytes"
        )));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("file exceeds size limit"));
    }
    Ok(Some(bytes))
}

fn logo(dir: &Path) -> io::Result<Option<Logo>> {
    let Some(bytes) = read(&dir.join("logo.png"), favicon::MAX_FILE)? else {
        return Ok(None);
    };
    favicon::validate(&bytes).map_err(|_| invalid("invalid or oversized PNG"))?;
    Ok(Some(Logo {
        path: asset_path("logo", "png", &bytes),
        bytes: bytes.into(),
    }))
}

impl Appearance {
    pub fn from_env(env: &Env) -> Self {
        // Unraid replaces a blank dropdown value with the entire list of options.
        let setting = |key| {
            env.raw(key)
                .filter(|&value| value != "inherit")
                .map(crate::jsenv::js_trim)
                .filter(|value| !value.is_empty())
        };
        let number = |key, range: RangeInclusive<u8>| {
            let raw = setting(key)?;
            let value = raw.parse().ok().filter(|v| range.contains(v));
            if value.is_none() {
                tracing::warn!(
                    "Ignoring {key}. Use a whole number from {} to {}.",
                    range.start(),
                    range.end()
                );
            }
            value
        };
        Self {
            // Keep the established fallback for an explicit unknown preset.
            typography: setting("TYPOGRAPHY").map(|s| Typography::select(s).unwrap_or_default()),
            theme: setting("THEME").and_then(|s| {
                let theme = Theme::select(s);
                if theme.is_none() {
                    tracing::warn!("Ignoring THEME. Choose classic, auto, ocean, forest or ember.");
                }
                theme
            }),
            background: setting("BACKGROUND").and_then(|s| {
                let choice = background(s);
                if choice.is_none() {
                    tracing::warn!("Ignoring BACKGROUND. Choose one of {BACKGROUNDS:?}.");
                }
                choice
            }),
            corner_radius: number("CORNER_RADIUS", RADIUS),
            gallery_spacing: number("GALLERY_SPACING", SPACING),
            name_size: number("NAME_SIZE", NAME),
            logo_size: number("LOGO_SIZE", LOGO),
            logo: None,
            watermark_position: setting("WATERMARK_POSITION").and_then(|s| {
                let position = Position::select(s);
                if position.is_none() {
                    tracing::warn!("Ignoring WATERMARK_POSITION. Use top-left, top-right, bottom-left, bottom-right or center.");
                }
                position
            }),
            watermark_size: number("WATERMARK_SIZE", MARK_SIZE),
            watermark_opacity: number("WATERMARK_OPACITY", OPACITY),
            protect_originals: setting("PROTECT_ORIGINALS").map(|s| match s.to_ascii_lowercase().as_str() {
                "false" => Ok(Protection::Off),
                "true" => Ok(Protection::Marked),
                "unmarked" => Ok(Protection::Unmarked),
                _ => Err(()),
            }),
            watermark: None,
            galleries: HashMap::new(),
            use_gallery_order: false,
            photo_text: PhotoTexts::new(),
        }
    }

    pub fn load(&mut self, dir: &Path) -> io::Result<()> {
        if let Some(bytes) = read(&dir.join("appearance.json"), MAX_JSON).map_err(|error| {
            io::Error::new(error.kind(), format!("cannot read appearance.json: {error}. Use a regular file the app user can read."))
        })? {
            self.merge(&bytes).map_err(|error| invalid(&format!("appearance.json: {error}")))?;
        }
        self.logo = logo(dir).unwrap_or_else(|error| {
            tracing::warn!("Ignoring logo.png: {error}");
            None
        });
        let protect = self.protection()?;
        self.watermark = read(&dir.join("watermark.png"), favicon::MAX_FILE)
            .and_then(|bytes| {
                bytes
                    .map(|png| {
                        Watermark::new(
                            &png,
                            self.watermark_position.unwrap_or_default(),
                            self.watermark_size.unwrap_or(20),
                            self.watermark_opacity.unwrap_or(65),
                            protect == Protection::Marked,
                        )
                        .map(Arc::new)
                    })
                    .transpose()
            })
            .map_err(|error| invalid(&format!("cannot use watermark.png: {error}. Use a readable, static PNG with visible artwork. Resize it to fit all limits (4 MiB file, 4096 pixels per side, 16 MiB decoded).")))?;
        self.copies()?;
        Ok(())
    }

    fn protection(&self) -> io::Result<Protection> {
        self.protect_originals
            .unwrap_or(Ok(Protection::Off))
            .map_err(|()| {
                invalid("PROTECT_ORIGINALS must be true, false, unmarked, inherit or blank")
            })
    }

    pub fn copies(&self) -> io::Result<Copies> {
        match (self.protection()?, &self.watermark) {
            (Protection::Unmarked, _) => Ok(Copies::Unmarked),
            (Protection::Marked, None) => Err(invalid(
                "protectOriginals requires watermark.png. Add a visible PNG with that name to the Config folder to keep originals protected.",
            )),
            (_, Some(mark)) => Ok(Copies::Marked(mark.clone())),
            (Protection::Off, None) => Ok(Copies::Plain),
        }
    }

    fn merge(&mut self, bytes: &[u8]) -> io::Result<()> {
        // Serde structs can also deserialize from positional arrays.
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Err(invalid("expected a JSON object"));
        }
        // Do not echo arbitrary input into logs.
        let file: Settings = serde_json::from_slice(bytes).map_err(|e| {
            invalid(&format!(
                "check JSON syntax, field names and types at line {}, column {}",
                e.line(),
                e.column()
            ))
        })?;
        self.galleries = galleries(file.galleries)?;
        self.photo_text = photo_text(file.photo_text)?;
        self.use_gallery_order = file.use_gallery_order;
        if let Some(name) = file.typography {
            self.typography
                .get_or_insert(Typography::select(name.trim()).ok_or_else(|| {
                    invalid("unknown typography. Use a preset such as modern or editorial.")
                })?);
        }
        if let Some(theme) = file.theme {
            self.theme.get_or_insert(theme.validate()?);
        }
        if let Some(name) = file.background {
            self.background
                .get_or_insert(background(name.trim()).ok_or_else(|| {
                    invalid(&format!(
                        "unknown background. Choose one of {BACKGROUNDS:?}."
                    ))
                })?);
        }
        if let Some(name) = file.watermark_position {
            self.watermark_position.get_or_insert(
                Position::select(name.trim())
                    .ok_or_else(|| invalid("unknown watermarkPosition. Use top-left, top-right, bottom-left, bottom-right or center."))?,
            );
        }
        if let Some(protect) = file.protect_originals {
            self.protect_originals.get_or_insert(Ok(protect));
        }
        for (key, value, range, target) in [
            (
                "cornerRadius",
                file.corner_radius,
                RADIUS,
                &mut self.corner_radius,
            ),
            (
                "gallerySpacing",
                file.gallery_spacing,
                SPACING,
                &mut self.gallery_spacing,
            ),
            ("nameSize", file.name_size, NAME, &mut self.name_size),
            ("logoSize", file.logo_size, LOGO, &mut self.logo_size),
            (
                "watermarkSize",
                file.watermark_size,
                MARK_SIZE,
                &mut self.watermark_size,
            ),
            (
                "watermarkOpacity",
                file.watermark_opacity,
                OPACITY,
                &mut self.watermark_opacity,
            ),
        ] {
            if let Some(px) = value {
                if !range.contains(&px) {
                    return Err(invalid(&format!(
                        "{key} must be from {} to {}",
                        range.start(),
                        range.end()
                    )));
                }
                target.get_or_insert(px);
            }
        }
        Ok(())
    }

    pub fn typography(&self) -> Typography {
        self.typography.unwrap_or_default()
    }

    pub fn background(&self) -> &'static str {
        self.background.unwrap_or("ambient")
    }

    pub fn automatic(&self) -> bool {
        matches!(self.theme, Some(Theme::Auto))
    }

    pub fn palette(&self, tint: Option<[u8; 3]>) -> Palette {
        self.theme.unwrap_or_default().palette(tint)
    }

    /// Shared across galleries, independent of their cover colours.
    pub fn stylesheet(&self) -> String {
        let mut css = self.typography().stylesheet();
        for (key, value) in [
            ("corner-radius", self.corner_radius),
            ("gallery-spacing", self.gallery_spacing),
            ("name-size", self.name_size),
            ("logo-size", self.logo_size.filter(|_| self.logo.is_some())),
        ] {
            if let Some(px) = value {
                writeln!(css, ":root {{ --{key}: {px}px; }}").expect("string");
            }
        }
        css
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn folder_only_and_empty_settings_preserve_the_default_style() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut style = Appearance::from_env(&Env::empty());
        style.load(dir.path())?;
        assert!(style.logo.is_none());
        assert_eq!(style.palette(None).background, "#060608");
        assert_eq!(style.palette(None).css, "");
        assert_eq!(style.stylesheet(), Typography::default().stylesheet());
        style.merge(br#"{"theme":"classic","typography":"modern"}"#)?;
        assert_eq!(style.stylesheet(), Typography::default().stylesheet());
        Ok(())
    }

    #[test]
    fn background_inherits_and_validates_even_with_an_override() -> io::Result<()> {
        assert_eq!(Appearance::default().background(), "ambient");
        let mut env = Env::empty();
        for choice in ["inherit", "", "unknown", "inherit|ambient|rain"] {
            env.set("BACKGROUND", choice);
            let mut style = Appearance::from_env(&env);
            assert_eq!(style.background(), "ambient");
            style.merge(br#"{"background":" Aurora "}"#)?;
            assert_eq!(style.background(), "aurora");
        }
        for choice in BACKGROUNDS {
            env.set("BACKGROUND", format!(" {} ", choice.to_uppercase()));
            let mut style = Appearance::from_env(&env);
            style.merge(br#"{"background":"still"}"#)?;
            assert_eq!(style.background(), choice);
            for invalid in [
                r#"{"background":"inherit"}"#,
                r#"{"background":"url(bad)"}"#,
                r#"{"background":null}"#,
                r#"{"background":"still","background":"rain"}"#,
            ] {
                assert!(style.merge(invalid.as_bytes()).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn imported_colours_are_data_even_with_environment_overrides() -> io::Result<()> {
        let json = r##"{"theme":{"background":"#090A0F","glass":"#223344","accent":"#03dac6","text":"#FFFFFF"},"background":"galaxy"}"##;
        let mut env = Env::empty();
        env.set("THEME", "inherit");
        env.set("BACKGROUND", "still");
        let mut style = Appearance::from_env(&env);
        style.merge(json.as_bytes())?;
        let palette = style.palette(None);
        assert_eq!(style.background(), "still");
        assert_eq!(palette.background, "#090a0f");
        assert!(palette.css.contains("--glow: #223344"));
        assert!(palette.css.contains("--accent: #03dac6"));
        assert!(palette.css.contains("--text: #ffffff"));
        assert_eq!(display_colour(0xff_ff_ff, false), "#333333");
        assert_eq!(display_colour(0, true), "#c0c0c0");

        env.set("THEME", "ocean");
        env.set("BACKGROUND", "inherit");
        let mut style = Appearance::from_env(&env);
        style.merge(json.as_bytes())?;
        assert_eq!(style.background(), "galaxy");
        assert_eq!(style.palette(None).background, "#05111d");
        for invalid in [
            json.replace("#223344", "</style>"),
            json.replace("#223344", "#+23456"),
            json.replace("#223344", "#fff"),
            json.replace("glass", "unknown"),
            json.replace("text", "accent"),
            json.replace(r##","text":"#FFFFFF""##, ""),
            json.replace(r##""#FFFFFF""##, r##""#FFFFFF","extra":true"##),
            r##"{"theme":["#112233","#112233","#ffffff","#ffffff"]}"##.into(),
        ] {
            assert!(style.merge(invalid.as_bytes()).is_err(), "{invalid}");
        }
        Ok(())
    }

    #[test]
    fn automatic_palette_bounds_and_fixed_overrides() -> io::Result<()> {
        let mut style = Appearance::default();
        style.merge(br#"{"theme":"auto"}"#)?;
        assert!(style.automatic());
        assert_eq!(style.palette(None).background, "#060608");
        let red = style.palette(Some([255, 0, 0]));
        assert_eq!(red.background, "#180808");
        assert!(red.css.contains("--accent: #eebebe"));
        assert!(red.css.contains("--header-bg: #2a1414ed"));
        // Worst-case bounds for every channel, including white behind the header.
        let linear = |c: f64| ((c / 255.0 + 0.055) / 1.055).powf(2.4);
        let header = 42.0 * 237.0 / 255.0 + 18.0;
        assert!((linear(190.0) + 0.05) / (linear(header) + 0.05) >= 4.5);
        for (theme, background) in [
            ("classic", "#060608"),
            ("ocean", "#05111d"),
            ("forest", "#07130f"),
            ("ember", "#180d09"),
        ] {
            let mut env = Env::empty();
            env.set("THEME", theme);
            let mut style = Appearance::from_env(&env);
            style.merge(br#"{"theme":"auto"}"#)?;
            assert!(!style.automatic());
            assert_eq!(style.palette(Some([255, 0, 0])).background, background);
        }
        Ok(())
    }

    #[test]
    fn explicit_environment_settings_win_individually() -> io::Result<()> {
        let mut env = Env::checking_registry();
        env.set("TYPOGRAPHY", "  AnaLOG ")
            .set("THEME", " Forest ")
            .set("CORNER_RADIUS", "32")
            .set("GALLERY_SPACING", "4")
            .set("NAME_SIZE", "36")
            .set("LOGO_SIZE", "24");
        let mut style = Appearance::from_env(&env);
        let example = include_bytes!("../../appearance.example.json");
        style.merge(example)?;
        assert!(style.stylesheet().contains("IBM Plex Mono"));
        assert_eq!(style.palette(None).background, "#07130f");
        assert_eq!(style.corner_radius, Some(32));
        assert_eq!(style.gallery_spacing, Some(4));
        assert_eq!(style.name_size, Some(36));
        assert_eq!(style.logo_size, Some(24));
        env.set("TYPOGRAPHY", " ")
            .set("THEME", "url(bad)")
            .set("CORNER_RADIUS", "500")
            .set("GALLERY_SPACING", "0")
            .set("NAME_SIZE", "2rem")
            .set("LOGO_SIZE", "");
        let mut style = Appearance::from_env(&env);
        style.merge(example)?;
        assert!(style.stylesheet().contains("Cormorant Garamond"));
        assert_eq!(style.palette(None).background, "#05111d");
        assert_eq!(style.corner_radius, Some(8));
        assert_eq!(style.gallery_spacing, Some(16));
        assert_eq!(style.name_size, Some(24));
        assert_eq!(style.logo_size, Some(56));
        Ok(())
    }

    #[test]
    fn invalid_files_fail_even_when_overridden_without_echoing_input() {
        let mut env = Env::empty();
        env.set("THEME", "ember").set("NAME_SIZE", "16");
        for json in [
            "{",
            "[]",
            "null",
            r#"{"theme":"unknown"}"#,
            r#"{"typography":"inherit"}"#,
            r#"{"protectOriginals":"inherit"}"#,
            r#"{"theme":"ember","theme":"forest"}"#,
            r#"{"typography":"</style><script>private"}"#,
            r#"{"logo":"../private"}"#,
            r#"{"cornerRadius":-1}"#,
            r#"{"cornerRadius":33}"#,
            r#"{"gallerySpacing":3}"#,
            r#"{"gallerySpacing":33}"#,
            r#"{"nameSize":15}"#,
            r#"{"nameSize":37}"#,
            r#"{"nameSize":22.5}"#,
            r#"{"nameSize":null}"#,
            r#"{"nameSize":"24"}"#,
            r#"{"logoSize":23}"#,
            r#"{"logoSize":81}"#,
            r#"{"watermarkPosition":"left"}"#,
            r#"{"watermarkSize":4}"#,
            r#"{"watermarkSize":51}"#,
            r#"{"watermarkOpacity":0}"#,
            r#"{"watermarkOpacity":101}"#,
            r#"{"protectOriginals":"true"}"#,
            r#"{"protectOriginals":null}"#,
            r#"{"watermark":"../private"}"#,
            r#"{"useGalleryOrder":"true"}"#,
            r#"{"galleries":[{"id":"film"},{"id":"film"}]}"#,
            r#"{"galleries":[{"id":"../private"}]}"#,
            r#"{"galleries":[{"id":"about"}]}"#,
            r#"{"galleries":[{"id":"film","cover":"../private.png"}]}"#,
            r#"{"galleries":[{"id":"film","cover":"assets\\private.jpg"}]}"#,
            r#"{"galleries":[{"id":"film","cover":"private.svg"}]}"#,
            r#"{"galleries":[{"id":"film","layout":"private"}]}"#,
            r#"{"galleries":[{"id":"film","cover":null}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":null}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":"private.jpg"}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":["private.jpg","private.jpg"]}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":["../private.jpg"]}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":[".private.png"]}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":["private\\x.png"]}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":["private\nx.jpg"]}]}"#,
            r#"{"galleries":[{"id":"film","photoOrder":["private.svg"]}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":null}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":[]}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"../private.jpg":[0,50]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":[0,1],"private.jpg":[2,3]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":[101,50]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":[0,-1]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":[50,50.5]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":[50]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":[0,1,2]}}]}"#,
            r#"{"galleries":[{"id":"film","focalPoints":{"private.jpg":["10%",90]}}]}"#,
            r#"{"galleries":[{"id":"film","src":"private"}]}"#,
            r#"{"photoText":null}"#,
            r#"{"photoText":[["film","a.jpg","Title","Description","Alt"]]}"#,
            r#"{"photoText":[{"gallery":"about","file":"a.jpg","alt":"private"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"../private.jpg","alt":"a"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","caption":null}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","copyright":null}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","copyright":42}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","copyright":"private\t"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","copyright":"a","copyright":"b"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","alt":"a","alt":"b"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","description":"\u0000"}]}"#,
            r#"{"photoText":[{"gallery":"film","file":"a.jpg","alt":"a"},{"gallery":"film","file":"a.jpg","alt":"b"}]}"#,
        ] {
            let mut style = Appearance::from_env(&env);
            let error = style.merge(json.as_bytes()).expect_err(json);
            assert!(!error.to_string().contains("private"));
        }
    }

    #[test]
    fn watermark_settings_are_validated_before_publication() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("watermark.png");
        fs::write(
            dir.path().join("appearance.json"),
            r#"{"protectOriginals":true,"watermarkPosition":"center","watermarkSize":5,"watermarkOpacity":1}"#,
        )?;
        let mut env = Env::checking_registry();
        let load = |env: &Env| {
            let mut style = Appearance::from_env(env);
            style.load(dir.path())?;
            Ok::<_, io::Error>(style.watermark)
        };
        assert!(load(&env).is_err());
        fs::write(&path, b"invalid")?;
        assert!(load(&env).is_err());
        image::RgbaImage::new(12, 12)
            .save(&path)
            .expect("transparent PNG");
        assert!(load(&env).is_err());
        fs::write(&path, favicon::BUNDLED)?;
        let expected = |position, size, opacity, protect| {
            Watermark::new(favicon::BUNDLED, position, size, opacity, protect).expect("mark")
        };
        assert_eq!(
            *load(&env)?.expect("mark"),
            expected(Position::Center, 5, 1, true)
        );
        env.set("WATERMARK_POSITION", " Top-LEFT ")
            .set("WATERMARK_SIZE", "50")
            .set("WATERMARK_OPACITY", "100")
            .set("PROTECT_ORIGINALS", " false ");
        assert_eq!(
            *load(&env)?.expect("mark"),
            expected(Position::TopLeft, 50, 100, false)
        );
        for invalid in [
            "maybe",
            "INHERIT",
            " inherit ",
            "|false|true",
            "inherit|false|true",
            "inherit|false|true|unmarked",
        ] {
            env.set("PROTECT_ORIGINALS", invalid);
            assert!(load(&env).is_err());
        }
        env.set("PROTECT_ORIGINALS", "")
            .set("WATERMARK_SIZE", "-1")
            .set("WATERMARK_OPACITY", "200")
            .set("WATERMARK_POSITION", "x");
        assert_eq!(
            *load(&env)?.expect("mark"),
            expected(Position::Center, 5, 1, true)
        );
        fs::remove_file(dir.path().join("appearance.json"))?;
        assert_eq!(
            *load(&env)?.expect("mark"),
            expected(Position::BottomRight, 20, 65, false)
        );
        fs::rename(&path, dir.path().join("elsewhere.png"))?;
        std::os::unix::fs::symlink("elsewhere.png", &path)?;
        assert!(load(&env).is_err());
        Ok(())
    }

    #[test]
    fn bound_mounted_files_and_skip_broken_logos() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("logo.png");
        let mut style = Appearance::default();
        fs::write(&path, &favicon::BUNDLED[..8])?;
        style.load(dir.path())?;
        assert!(style.logo.is_none());
        File::create(&path)?.set_len(favicon::MAX_FILE + 1)?;
        assert!(logo(dir.path()).is_err());
        let json = dir.path().join("appearance.json");
        File::create(&json)?.set_len(MAX_JSON + 1)?;
        assert!(style.load(dir.path()).is_err());
        fs::remove_file(&path)?;
        fs::remove_file(&json)?;
        fs::write(dir.path().join("other.png"), favicon::BUNDLED)?;
        std::os::unix::fs::symlink("other.png", path)?;
        assert!(logo(dir.path()).is_err());
        fs::write(dir.path().join("other.json"), "{}")?;
        std::os::unix::fs::symlink("other.json", json)?;
        assert!(style.load(dir.path()).is_err());
        Ok(())
    }
}
