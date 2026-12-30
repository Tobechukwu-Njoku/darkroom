//! Match only final gallery entries. No configured filename or visitor input
//! is ever opened as a photo path.
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::Value;

use super::{
    Library, files, image_route,
    manifest::{Photo, Variant, digest, original_id},
};
use crate::appearance;

const MAX_JSON: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Download {
    #[default]
    Off,
    Original,
    Web,
}

impl Download {
    pub fn segment(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Original => Some("original"),
            Self::Web => Some("web"),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    gallery: String,
    #[serde(default)]
    default: Download,
    #[serde(default)]
    photos: Vec<Choice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    file: String,
    mode: Download,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Selections {
    settings: Option<(PathBuf, String)>,
    pub web: HashSet<String>,
}

impl Selections {
    // A settings edit must also revoke old URLs while a rebuild is pending
    // or if some unrelated input prevents publishing new pages.
    pub fn current(&self) -> bool {
        self.settings.as_ref().is_some_and(|(path, hash)| {
            matches!(appearance::read(path, MAX_JSON), Ok(Some(bytes)) if digest(&bytes) == *hash)
        })
    }
}

impl Photo {
    pub(super) fn web_width(&self) -> u32 {
        // Stay below the 1600 default for an unadorned public image URL.
        // A new full-size copy of a small photo cannot take that URL over.
        self.first_width(1200)
    }

    pub(super) fn web_copy(&self) -> Option<&Variant> {
        let width = self.web_width();
        self.variants
            .iter()
            .find(|v| v.w == width && v.format == "webp" && v.stamp.is_some())
    }
}

fn rules(bytes: &[u8]) -> io::Result<HashMap<String, Rule>> {
    let mut rules = HashMap::new();
    for entry in serde_json::from_slice::<Vec<Rule>>(bytes)? {
        let mut names = HashSet::new();
        for choice in &entry.photos {
            appearance::photo_name(&choice.file)?;
            if !names.insert(&choice.file) {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        if !appearance::valid_gallery_id(&entry.gallery)
            || rules.insert(entry.gallery.clone(), entry).is_some()
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(rules)
}

impl Library {
    // Public caches may already contain a full-size WebP identical to the
    // source. Leave it available for ordinary image requests. Never publish
    // it as a web download. Marked and protected copies pass this check
    // during manifest admission. Serving rechecks the same verified stamp.
    fn distinct_web_copy(&self, photo: &Photo) -> bool {
        let Some(copy) = photo.web_copy() else {
            return false;
        };
        photo.copy_id.is_some()
            || copy.bytes != photo.source.size
            || files::source(&self.cache, &copy.file).is_ok_and(|mut file| {
                original_id(&mut file, photo.source).is_ok_and(|id| id != photo.id)
                    && files::Stamp::read(&file).ok() == copy.stamp
            })
    }

    pub(crate) fn select_downloads(&mut self, dir: &Path, model: &mut Value) {
        let path = dir.join("downloads.json");
        let Ok(Some(bytes)) = appearance::read(&path, MAX_JSON) else {
            tracing::warn!("downloads disabled: missing or unreadable downloads.json");
            return;
        };
        let Ok(rules) = rules(&bytes) else {
            tracing::warn!(
                "downloads disabled: check gallery IDs, filenames and modes in downloads.json"
            );
            return;
        };
        self.downloads.settings = Some((path, digest(&bytes)));
        for gallery in model["categories"]
            .as_array_mut()
            .expect("validated categories")
        {
            let Some(rule) = rules.get(gallery["id"].as_str().expect("gallery ID")) else {
                continue;
            };
            let choices: HashMap<_, _> = rule
                .photos
                .iter()
                .map(|p| (p.file.as_str(), p.mode))
                .collect();
            let mut tiles = Vec::new();
            let mut names = HashMap::new();
            for tile in gallery["photos"].as_array_mut().expect("validated photos") {
                if !tile["photoId"].is_string() || tile["placeholder"] == true {
                    continue;
                }
                let src = tile["src"].as_str().expect("verified source");
                let file = src.split('?').next().expect("source");
                let Some(path) = image_route(&format!("/{file}")).into_path() else {
                    continue;
                };
                let name = path.rsplit('/').next().expect("filename");
                if choices.contains_key(name) {
                    *names.entry(name.to_owned()).or_insert(0usize) += 1;
                }
                tiles.push((tile, path));
            }
            for (tile, path) in tiles {
                let name = path.rsplit('/').next().expect("filename");
                let mode = match choices.get(name) {
                    Some(_) if names[name] != 1 => Download::Off,
                    Some(choice) => *choice,
                    None => rule.default,
                };
                match mode {
                    Download::Off => (),
                    Download::Original if self.copies.id().is_none() => {
                        tile["download"] = "original".into();
                    }
                    Download::Web | Download::Original => {
                        if self.distinct_web_copy(&self.photos[&path]) {
                            tile["download"] = "web".into();
                        }
                        self.downloads.web.insert(path);
                    }
                }
            }
        }
    }
}
