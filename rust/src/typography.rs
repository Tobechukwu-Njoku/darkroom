//! Only the faces in a selected preset reach the stylesheet, preload links and asset map.
use std::{fmt::Write as _, sync::OnceLock};

use crate::pages::asset_path;

#[derive(Debug)]
pub(crate) struct Font {
    family: &'static str,
    fallback: &'static str,
    min: u16,
    max: u16,
    stem: &'static str,
    path: OnceLock<String>,
    pub bytes: &'static [u8],
    pub licence_path: &'static str,
    pub licence: &'static str,
}

impl Font {
    pub fn path(&self) -> &str {
        self.path
            .get_or_init(|| asset_path(self.stem, "woff2", self.bytes))
    }
}

const SANS: &str = "system-ui, -apple-system, sans-serif";
const SERIF: &str = "Georgia, serif";
const MONO: &str = "ui-monospace, monospace";

static INTER: Font = Font {
    family: "Inter",
    fallback: "'Geist', 'Montserrat', system-ui, -apple-system, sans-serif",
    min: 200,
    max: 500,
    stem: "InterVariable",
    path: OnceLock::new(),
    bytes: include_bytes!("../assets/InterVariable.woff2"),
    licence_path: "/assets/Inter-OFL.txt",
    licence: include_str!("../assets/OFL.txt"),
};

// Keep the embedded file, notice and both public paths tied to one package name.
macro_rules! font {
    ($id:ident, $slug:literal, $family:literal, $fallback:ident, $min:literal, $max:literal) => {
        static $id: Font = Font {
            family: $family,
            fallback: $fallback,
            min: $min,
            max: $max,
            stem: $slug,
            path: OnceLock::new(),
            bytes: include_bytes!(concat!("../assets/fonts/", $slug, ".woff2")),
            licence_path: concat!("/assets/", $slug, "-OFL.txt"),
            licence: include_str!(concat!("../assets/fonts/", $slug, "-OFL.txt")),
        };
    };
}

font!(
    PLAYFAIR,
    "playfair-display",
    "Playfair Display",
    SERIF,
    400,
    900
);
font!(SOURCE, "source-sans-3", "Source Sans 3", SANS, 200, 900);
font!(
    CORMORANT,
    "cormorant-garamond",
    "Cormorant Garamond",
    SERIF,
    300,
    700
);
font!(MANROPE, "manrope", "Manrope", SANS, 200, 800);
font!(BODONI, "bodoni-moda", "Bodoni Moda", SERIF, 400, 900);
font!(DM, "dm-sans", "DM Sans", SANS, 100, 1000);
font!(
    LIBRE,
    "libre-baskerville",
    "Libre Baskerville",
    SERIF,
    400,
    700
);
font!(SPACE, "space-grotesk", "Space Grotesk", SANS, 300, 700);
font!(PLEX, "ibm-plex-mono", "IBM Plex Mono", MONO, 400, 400);
font!(LORA, "lora", "Lora", SERIF, 400, 700);
font!(NUNITO, "nunito-sans", "Nunito Sans", SANS, 200, 1000);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Typography {
    name: &'static str,
    heading: &'static Font,
    body: &'static Font,
}

const fn preset(name: &'static str, heading: &'static Font, body: &'static Font) -> Typography {
    Typography {
        name,
        heading,
        body,
    }
}

const MODERN: Typography = preset("modern", &INTER, &INTER);
const PRESETS: &[Typography] = &[
    MODERN,
    preset("editorial", &PLAYFAIR, &SOURCE),
    preset("gallery", &CORMORANT, &INTER),
    preset("scandinavian", &MANROPE, &MANROPE),
    preset("cinematic", &BODONI, &DM),
    preset("documentary", &LIBRE, &SOURCE),
    preset("analog", &SPACE, &PLEX),
    preset("natural", &LORA, &NUNITO),
];

impl Default for Typography {
    fn default() -> Self {
        MODERN
    }
}

impl Typography {
    pub fn select(value: &str) -> Self {
        PRESETS
            .iter()
            .find(|preset| preset.name.eq_ignore_ascii_case(value))
            .copied()
            .unwrap_or_default()
    }

    pub fn fonts(self) -> impl Iterator<Item = &'static Font> {
        let second = (!std::ptr::eq(self.heading, self.body)).then_some(self.body);
        std::iter::once(self.heading).chain(second)
    }

    pub fn stylesheet(self) -> String {
        let mut css = String::new();
        for font in self.fonts() {
            let mut weights = font.min.to_string();
            if font.max != font.min {
                write!(weights, " {}", font.max).expect("string");
            }
            writeln!(
                css,
                "@font-face {{ font-family: '{}'; font-weight: {weights}; font-display: swap; src: url(\"{}\") format(\"woff2\"); }}",
                font.family, font.path()
            ).expect("string");
        }
        writeln!(
            css,
            ":root {{ --heading: '{}', {}; --heading-weight: {}; --font: '{}', {}; --body-weight: {}; }}",
            self.heading.family, self.heading.fallback, self.heading.min,
            self.body.family, self.body.fallback, self.body.min.max(300)
        ).expect("string");
        css.push_str(include_str!("../assets/site.css"));
        css
    }
}
