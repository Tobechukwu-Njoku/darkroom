//! Listing the image files in one folder of `PHOTOS_DIR`.
//!
//! Only as much as the content model needs: whether a gallery folder holds any photo, and the
//! first image in `about/`. Reading dimensions, EXIF orientation and the manifest is photo
//! discovery, a later change.

use std::path::{Path, PathBuf};

/// The extensions `server.js`'s `IMAGE_RE` accepts, lowercased.
const IMAGE_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "avif", "gif"];

/// Where the photos for a gallery come from. A test supplies a fixed list; the server reads a
/// folder. Keeping it behind a trait is what lets every configuration test be hermetic — and it
/// is why [`crate::router`] can be built with no photos at all.
pub trait Photos: std::fmt::Debug + Send + Sync {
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
#[derive(Debug, Clone)]
pub struct DirPhotos {
    root: PathBuf,
}

impl DirPhotos {
    /// Reads from `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Photos for DirPhotos {
    fn images_in(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = match std::fs::read_dir(self.root.join(folder)) {
            Ok(entries) => entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|name| is_image(name))
                .collect(),
            Err(_) => return Vec::new(),
        };
        names.sort_by(|a, b| natural_cmp(a, b));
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

/// `a.localeCompare(b, undefined, { numeric: true })`, enough of it for file names.
///
/// Runs of ASCII digits compare as numbers, everything else case-insensitively first and by code
/// point only to break a tie, so `2.jpg` sorts before `10.jpg` and `B.jpg` before `a1.jpg` does
/// not happen. This is the ordering the gallery listing needs; proving it matches ICU across the
/// whole of a photo folder is photo discovery's item 21, and this will be revisited there.
#[must_use]
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(cx), Some(cy)) => {
                if cx.is_ascii_digit() && cy.is_ascii_digit() {
                    let nx = take_number(&mut x);
                    let ny = take_number(&mut y);
                    match nx.cmp(&ny) {
                        Ordering::Equal => {}
                        other => return other,
                    }
                } else {
                    x.next();
                    y.next();
                    let folded = cx.to_lowercase().cmp(cy.to_lowercase());
                    match folded {
                        Ordering::Equal => {}
                        other => return other,
                    }
                }
            }
        }
    }
}

fn take_number(it: &mut std::iter::Peekable<std::str::Chars<'_>>) -> u128 {
    let mut n: u128 = 0;
    while let Some(c) = it.peek().copied() {
        if !c.is_ascii_digit() {
            break;
        }
        it.next();
        // A file name with more than 38 digits in a row stops accumulating rather than wrapping.
        n = n
            .saturating_mul(10)
            .saturating_add(u128::from(c as u8 - b'0'));
    }
    n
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
            "a.jpg", "a.JPEG", "a.png", "a.webp", "a.avif", "a.gif", "a.b.Png",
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
            Ordering::Less,
            "a tie breaks by code point"
        );
        assert_eq!(natural_cmp("a.jpg", "B.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("a.jpg", "a.jpg"), Ordering::Equal);
        assert_eq!(natural_cmp("a1.jpg", "a.jpg"), Ordering::Greater);
    }
}
