//! Count possible gallery entries, without opening curated paths or rendering pages.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::appearance::PhotoTexts;
use crate::content::Content;
use crate::photos::{self, CaptionFields};

use super::Report;

// A second match cancels the adjustment for this gallery and filename.
type LabelChanges<'a> = HashMap<(&'a str, &'a str), Option<(bool, bool)>>;

pub(super) struct Descriptions<'a> {
    folders: HashMap<&'a str, &'a str>,
    curated: HashMap<String, Vec<(&'a str, &'a Value)>>,
    edits: &'a PhotoTexts,
    pending: LabelChanges<'a>,
    checked: usize,
    positional: usize,
}

impl<'a> Descriptions<'a> {
    pub(super) fn new(content: &'a Content, edits: &'a PhotoTexts) -> Self {
        let mut check = Self {
            folders: HashMap::new(),
            curated: HashMap::new(),
            edits,
            pending: HashMap::new(),
            checked: 0,
            positional: 0,
        };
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
                check.folders.insert(folder, id);
            }
            for tile in category["photos"].as_array().expect("validated photos") {
                let src = tile["src"].as_str().expect("validated photo");
                if let Some(path) = photos::local_path(src).into_path() {
                    check.curated.entry(path).or_default().push((id, tile));
                }
            }
        }
        check
    }

    pub(super) fn inspect(&mut self, path: &Path, fields: Option<&CaptionFields>) {
        let Some(path) = path.to_str() else { return };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut auto = self.folders.get(folder).copied();
        let tiles = self.curated.get(path);
        if auto.is_none() && tiles.is_none() {
            return;
        }
        let subject = photos::has_subject(name);
        let positional = |tile: &Value| {
            photos::photo_text(tile).is_none()
                && !fields.is_some_and(|f| {
                    (f.title && tile.get("caption").is_none())
                        || (f.description && tile.get("description").is_none())
                })
        };
        let mut count = |gallery, tile: &Value| {
            self.checked += 1;
            if subject {
                return;
            }
            let before = positional(tile);
            self.positional += usize::from(before);
            if let Some(edit) = self.edits.get(gallery).and_then(|photos| photos.get(name)) {
                let mut edited = tile.clone();
                edit.apply(&mut edited);
                // As in the renderer, ambiguous filenames keep their original text.
                self.pending
                    .entry((&edit.gallery, &edit.file))
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some((before, positional(&edited))));
            }
        };
        for &(gallery, tile) in tiles.into_iter().flatten() {
            // A curated entry only suppresses discovery in its own gallery.
            if Some(gallery) == auto {
                auto = None;
            }
            if tile["placeholder"] != true {
                count(gallery, tile);
            }
        }
        if let Some(id) = auto {
            count(id, &Value::Null);
        }
    }

    pub(super) fn report(mut self, report: &mut Report) {
        for (before, after) in self.pending.into_values().flatten() {
            self.positional -= usize::from(before);
            self.positional += usize::from(after);
        }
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
