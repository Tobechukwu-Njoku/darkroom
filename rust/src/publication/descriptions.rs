//! Count possible gallery entries, without opening curated paths or rendering pages.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::content::Content;
use crate::photos::{self, CaptionFields};

use super::Report;

#[derive(Default)]
pub(super) struct Descriptions<'a> {
    folders: HashSet<&'a str>,
    curated: HashMap<String, Vec<(&'a str, &'a Value)>>,
    checked: usize,
    positional: usize,
}

impl<'a> Descriptions<'a> {
    pub(super) fn new(content: &'a Content) -> Self {
        let mut check = Self::default();
        let mut seen = HashSet::new();
        for category in content.model["categories"]
            .as_array()
            .expect("validated categories")
        {
            let id = category["id"].as_str().expect("validated id");
            // As in Site::new, repeated gallery IDs share one page.
            if !seen.insert(id) {
                continue;
            }
            let folder = content.folders.get(id).map_or(id, String::as_str);
            if content.model["autoScanFolders"] == true {
                check.folders.insert(folder);
            }
            for tile in category["photos"].as_array().expect("validated photos") {
                let src = tile["src"].as_str().expect("validated photo");
                if let Some(path) = photos::local_path(src).into_path() {
                    check.curated.entry(path).or_default().push((folder, tile));
                }
            }
        }
        check
    }

    pub(super) fn inspect(&mut self, path: &Path, fields: Option<&CaptionFields>) {
        let Some(path) = path.to_str() else { return };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut auto = self.folders.contains(folder);
        let tiles = self.curated.get(path);
        if !auto && tiles.is_none() {
            return;
        }
        let subject = photos::has_subject(name);
        for &(gallery, tile) in tiles.into_iter().flatten() {
            // A curated entry only suppresses discovery in its own gallery.
            if gallery == folder {
                auto = false;
            }
            if tile["placeholder"] != true {
                self.checked += 1;
                if !subject
                    && photos::photo_text(tile).is_none()
                    && !fields.is_some_and(|f| {
                        (f.title && tile.get("caption").is_none())
                            || (f.description && tile.get("description").is_none())
                    })
                {
                    self.positional += 1;
                }
            }
        }
        if auto {
            self.checked += 1;
            if !subject && fields.is_none() {
                self.positional += 1;
            }
        }
    }

    pub(super) fn report(&self, report: &mut Report) {
        report.summary.push(format!(
            "Screen reader descriptions — gallery entries checked: {}. Position labels only: {}.",
            self.checked, self.positional
        ));
        if self.positional > 0 {
            report.advice.push(
                "Describe what the photo shows. Replace camera numbers with a short subject in new export names. For existing links, keep the name and add alt text in content.json.".into(),
            );
        }
    }
}
