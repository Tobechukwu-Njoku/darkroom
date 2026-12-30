//! Photographs shared by the content model, rendered site and legacy routes.
mod captions;
mod colour;
mod downloads;
pub(crate) use downloads::Download;
mod duplicates;
pub(crate) use duplicates::Duplicates;
mod encode;
pub(crate) use encode::Pipeline;
mod files;
mod galleries;
pub(crate) use galleries::discover_galleries;
mod heif;
mod inspection;
mod jxl;
mod manifest;
mod metadata;
mod model;
mod preflight;
pub use preflight::check_metadata;
pub(crate) use preflight::{CaptionFields, CaptionIndex, metadata_report};
mod quality;
pub(crate) use quality::quality_report;
pub use quality::{QualityReport, check_quality};
mod serving;
mod viewer;
mod watermark;
pub(crate) use watermark::{Position, Watermark};
mod webp;
mod writes;
pub(crate) use manifest::Library;
pub(crate) use model::{encoded, has_subject, label_positions, local_path, photo_id, photo_text};
pub(crate) use serving::image_route;
pub(crate) use writes::Writes;

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use icu_collator::options::CollatorOptions;
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use icu_locale::{Locale, LocaleCanonicalizer};

static DEFAULT_COLLATOR: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    numeric_collator(None).expect("bundled ICU collation data includes the root locale")
});

pub(crate) fn image_path(src: &str) -> Option<&str> {
    let path = src.trim_start_matches('/');
    (!path.is_empty() && !path.contains(|c: char| c == '\\' || c.is_control() || c == ':'))
        .then_some(path)
}

fn numeric_collator(locale: Option<Locale>) -> Option<CollatorBorrowed<'static>> {
    let mut preferences = locale.map_or_else(CollatorPreferences::default, Into::into);
    preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    Collator::try_new(preferences, CollatorOptions::default()).ok()
}

fn parse_process_locale(raw: &str) -> Option<Locale> {
    // The encoding and POSIX modifiers are outside the locale identifier used by Intl.
    let base = raw.split(['.', '@']).next()?.replace('_', "-");
    if matches!(base.as_str(), "C" | "POSIX") {
        return None;
    }
    let locale = if base.eq_ignore_ascii_case("en-US-posix") {
        // V8 resolves this ICU default to en-US for Intl.Collator.
        "en-US"
    } else if base.eq_ignore_ascii_case("no-NO-NY") {
        // POSIX Nynorsk has a two-letter variant, which is not valid BCP 47.
        "nn-NO"
    } else {
        &base
    };
    let mut locale = locale.parse().ok()?;
    LocaleCanonicalizer::new_extended().canonicalize(&mut locale);
    Some(locale)
}

const IMAGE_EXTENSIONS: [&str; 9] = [
    "jpg", "jpeg", "png", "webp", "avif", "heic", "heif", "jxl", "gif",
];

// Inputs that must never be used as a browser fallback. Keep this policy
// independent of whether the owner allows direct access to the source.
fn needs_webp(path: &str) -> bool {
    heif::Codec::for_path(path).is_some() || jxl::matches(path)
}

/// Where the photos for a gallery come from. A test supplies a fixed list; the server reads a
/// folder. Keeping it behind a trait is what lets every configuration test be hermetic — and it
/// is why [`crate::router`] can be built with no photos at all.
pub trait Photos: std::fmt::Debug + Send + Sync {
    /// Nonempty top-level folders. The server only counts displayable photos.
    fn gallery_folders(&self) -> Vec<String> {
        Vec::new()
    }

    /// The image file names in `folder` (a path relative to `PHOTOS_DIR`), in the order the site
    /// shows them. Anything unreadable is an empty folder, as it is in Node.
    fn images_in(&self, folder: &str) -> Vec<String>;
}

/// No photos anywhere: every gallery is empty.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPhotos;

impl Photos for NoPhotos {
    fn images_in(&self, _folder: &str) -> Vec<String> {
        Vec::new()
    }
}

/// The real `PHOTOS_DIR`.
#[derive(Clone)]
pub struct DirPhotos {
    root: PathBuf,
    collator: Option<Arc<CollatorBorrowed<'static>>>,
}

impl std::fmt::Debug for DirPhotos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirPhotos")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl DirPhotos {
    /// Reads from `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_locale(root, None)
    }

    pub(crate) fn with_locale(root: impl Into<PathBuf>, locale: Option<&str>) -> Self {
        Self {
            root: root.into(),
            collator: locale
                .and_then(parse_process_locale)
                .and_then(|locale| numeric_collator(Some(locale)))
                .map(Arc::new),
        }
    }
}

impl Photos for DirPhotos {
    fn gallery_folders(&self) -> Vec<String> {
        // Preliminary model for check and content-js. Rendering always uses
        // the verified Library, including on the first request.
        files::root(&self.root)
            .and_then(|dir| files::visible(&dir, |_| {}))
            .unwrap_or_default()
            .into_iter()
            .filter(|(name, kind)| {
                *kind == files::Entry::Directory && !self.images_in(name).is_empty()
            })
            .map(|(name, _)| name)
            .collect()
    }

    fn images_in(&self, folder: &str) -> Vec<String> {
        let Ok(entries) = files::root(&self.root)
            .and_then(|dir| files::open(&dir, folder, true))
            .and_then(|dir| files::entries(&dir, |_| {}))
        else {
            return Vec::new();
        };
        let mut names: Vec<_> = entries
            .into_iter()
            .filter(|(_, entry)| *entry != files::Entry::Directory)
            // content-js mirrors Node's replacement characters. File lookups
            // always use the separate, lossless inventory.
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .filter(|name| is_image(name))
            .collect();
        let collator = self.collator.as_deref().unwrap_or(&DEFAULT_COLLATOR);
        names.sort_by(|a, b| collator.compare(a, b));
        names
    }
}

/// True for a file `server.js` would list: not a dotfile, and an image extension.
#[must_use]
pub fn is_image(name: &str) -> bool {
    if name.starts_with('.') {
        return false;
    }
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// Unicode numeric collation for the default English order used by Node in the image.
/// Equal names retain their input order in a stable sort.
#[must_use]
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    DEFAULT_COLLATOR.compare(a, b)
}

/// A fixed set of folders, for tests.
#[derive(Debug, Default, Clone)]
pub struct FixedPhotos {
    folders: Vec<(String, Vec<String>)>,
}

impl FixedPhotos {
    /// Adds one folder and its already-ordered file names.
    #[must_use]
    pub fn with(mut self, folder: &str, names: &[&str]) -> Self {
        self.folders.push((
            folder.to_owned(),
            names.iter().map(|s| (*s).to_owned()).collect(),
        ));
        self
    }
}

impl Photos for FixedPhotos {
    fn gallery_folders(&self) -> Vec<String> {
        self.folders
            .iter()
            .filter(|(name, files)| files::valid(name) && files.iter().any(|f| is_image(f)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn images_in(&self, folder: &str) -> Vec<String> {
        self.folders
            .iter()
            .find(|(name, _)| name == folder)
            .map_or_else(Vec::new, |(_, names)| {
                let mut names: Vec<String> =
                    names.iter().filter(|n| is_image(n)).cloned().collect();
                names.sort_by(|a, b| natural_cmp(a, b));
                names
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_image_files_count() {
        for name in [
            "a.jpg", "a.JPEG", "a.png", "a.webp", "a.avif", "a.HEIC", "a.heif", "a.JXL", "a.gif",
            "a.b.Png",
        ] {
            assert!(is_image(name), "{name}");
        }
        for name in [".hidden.jpg", "a.txt", "a.jpg.txt", "jpg", "a.", ""] {
            assert!(!is_image(name), "{name}");
        }
    }

    #[test]
    fn file_names_order_numerically() {
        let photos = FixedPhotos::default().with(
            "featured",
            &["10-b.jpg", "2-a.jpg", "notes.txt", "1-c.jpg", ".hidden.jpg"],
        );
        assert_eq!(
            photos.images_in("featured"),
            ["1-c.jpg", "2-a.jpg", "10-b.jpg"]
        );
        assert_eq!(photos.images_in("fauna"), Vec::<String>::new());
    }

    #[test]
    fn natural_order_handles_the_awkward_cases() {
        use std::cmp::Ordering;
        assert_eq!(natural_cmp("2.jpg", "10.jpg"), Ordering::Less);
        assert_eq!(
            natural_cmp("02.jpg", "2.jpg"),
            Ordering::Equal,
            "leading zeroes do not break a numeric tie"
        );
        assert_eq!(natural_cmp("a.jpg", "B.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("a.jpg", "A.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("é.jpg", "z.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("é.jpg", "e\u{301}.jpg"), Ordering::Equal);
        assert_eq!(natural_cmp("a.jpg", "a.jpg"), Ordering::Equal);
        assert_eq!(natural_cmp("a1.jpg", "a.jpg"), Ordering::Greater);
    }
}
