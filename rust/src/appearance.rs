//! Appearance is a startup snapshot. Keep font hints, page rebuilds and form responses in sync.
use std::{
    fmt::Write as _,
    fs::File,
    io::{self, Read},
    ops::RangeInclusive,
    path::Path,
};

use axum::body::Bytes;
use rustix::fs::{Mode, OFlags, open};
use serde::{Deserialize, Deserializer};

use crate::{favicon, jsenv::Env, pages::asset_path, typography::Typography};

const MAX_JSON: u64 = 16 * 1024;
const RADIUS: RangeInclusive<u8> = 0..=32;
const SPACING: RangeInclusive<u8> = 4..=32;
const NAME: RangeInclusive<u8> = 16..=36;
const LOGO: RangeInclusive<u8> = 24..=80;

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
    theme: Option<String>,
    #[serde(deserialize_with = "present")]
    corner_radius: Option<u8>,
    #[serde(deserialize_with = "present")]
    gallery_spacing: Option<u8>,
    #[serde(deserialize_with = "present")]
    name_size: Option<u8>,
    #[serde(deserialize_with = "present")]
    logo_size: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default)]
enum Theme {
    #[default]
    Classic,
    Auto,
    Ocean,
    Forest,
    Ember,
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
    corner_radius: Option<u8>,
    pub gallery_spacing: Option<u8>,
    name_size: Option<u8>,
    logo_size: Option<u8>,
    pub logo: Option<Logo>,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

// Open the fixed entry once. Reject symlinks, avoid blocking on a FIFO, and
// bound reads on the descriptor even if a file grows during startup.
fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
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
        let setting = |key| Some(env.get_or_empty(key)).filter(|s| !s.is_empty());
        let pixels = |key, range: RangeInclusive<u8>| {
            let raw = setting(key)?;
            let value = raw.parse().ok().filter(|v| range.contains(v));
            if value.is_none() {
                tracing::warn!("Ignoring {key}. Expected an integer in {range:?}.");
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
            corner_radius: pixels("CORNER_RADIUS", RADIUS),
            gallery_spacing: pixels("GALLERY_SPACING", SPACING),
            name_size: pixels("NAME_SIZE", NAME),
            logo_size: pixels("LOGO_SIZE", LOGO),
            logo: None,
        }
    }

    pub fn load(&mut self, dir: &Path) -> io::Result<()> {
        if let Some(bytes) = read(&dir.join("appearance.json"), MAX_JSON)? {
            self.merge(&bytes)?;
        }
        self.logo = logo(dir).unwrap_or_else(|error| {
            tracing::warn!("Ignoring logo.png: {error}");
            None
        });
        Ok(())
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
        if let Some(name) = file.typography {
            self.typography.get_or_insert(
                Typography::select(name.trim()).ok_or_else(|| invalid("unknown typography"))?,
            );
        }
        if let Some(name) = file.theme {
            self.theme
                .get_or_insert(Theme::select(name.trim()).ok_or_else(|| invalid("unknown theme"))?);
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
        ] {
            if let Some(px) = value {
                if !range.contains(&px) {
                    return Err(invalid(&format!("{key} must be in {range:?}")));
                }
                target.get_or_insert(px);
            }
        }
        Ok(())
    }

    pub fn typography(&self) -> Typography {
        self.typography.unwrap_or_default()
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
        assert!(style.palette(None).css.is_empty());
        assert_eq!(style.stylesheet(), Typography::default().stylesheet());
        style.merge(br#"{"theme":"classic","typography":"modern"}"#)?;
        assert_eq!(style.stylesheet(), Typography::default().stylesheet());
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
    fn nonblank_environment_settings_win_individually() -> io::Result<()> {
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
        ] {
            let mut style = Appearance::from_env(&env);
            let error = style.merge(json.as_bytes()).expect_err(json);
            assert!(!error.to_string().contains("private"));
        }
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
