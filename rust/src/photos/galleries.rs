//! Folder names are display text and exact inventory keys. Only the derived
//! ASCII ID goes into routes, share links and favourites.
use std::collections::{HashMap, HashSet};
use std::io::Read;

use serde_json::{Value, json};

use super::{Library, Photos, files, manifest::digest, natural_cmp};

impl Library {
    pub(super) fn gallery_introduction(&self, folder: &str) -> Option<String> {
        const NAME: &str = "description.txt";
        const LIMIT: usize = 2048;
        // Use the exact entry from this scan, even on case-insensitive mounts.
        let (_, entry) = self
            .directories
            .get(folder)?
            .iter()
            .find(|(n, _)| n == NAME)?;
        let root = files::root(&self.root).ok()?;
        let dir = files::open(&root, folder, true).ok()?;
        let file = files::open(&dir, NAME, false).ok()?;
        if !entry.matches(&file).ok()? {
            return None;
        }
        let mut text = String::new();
        file.take(LIMIT as u64 + 1).read_to_string(&mut text).ok()?;
        if text.len() > LIMIT
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return None;
        }
        let text = text.trim_start_matches('\u{feff}').trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

fn eligible(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.starts_with(['.', '_', '@', '#', '$'])
        || !trimmed.chars().any(char::is_alphanumeric)
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !crate::content::reserved_gallery_id(&lower)
        && !matches!(
            lower.as_str(),
            "photo"
                | "index.html"
                | "sitemap.xml"
                | "robots.txt"
                | "favicon.ico"
                | "favicon.png"
                | "system volume information"
                | "lost+found"
                | "thumbnails"
                | "recycle bin"
        )
}

// No first-come allocation. A colliding folder may arrive (or finish
// encoding) later, and must never take over a previously shared link.
fn route(name: &str) -> String {
    let words: Vec<_> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let slug = words.join("-");
    if name == words.join(" ") && slug.len() <= 80 {
        return slug;
    }
    // Simple names never contain "--". Hash the original UTF-8 bytes,
    // keeping distinct spellings distinct and long favourite keys bounded.
    let prefix = if slug.is_empty() { "gallery" } else { &slug };
    format!(
        "{}--{}",
        &prefix[..prefix.len().min(60)],
        &digest(name.as_bytes())[..16]
    )
}

fn title(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || matches!(c, '-' | '_'))
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .expect("word")
                .to_uppercase()
                .chain(chars)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn discover_galleries(
    photos: &dyn Photos,
    categories: &mut Vec<Value>,
) -> HashMap<String, String> {
    let mut names = photos.gallery_folders();
    names.retain(|name| eligible(name));
    if names.is_empty() {
        // Preserve the bundled demo until a real gallery is ready.
        return HashMap::new();
    }
    // Exact built-in names retain their order, layouts and editorial overrides.
    categories.retain(|c| names.iter().any(|name| c["id"] == *name));
    names.retain(|name| !categories.iter().any(|c| c["id"] == *name));
    names.sort_by(|a, b| natural_cmp(a, b).then_with(|| a.cmp(b)));
    // The menu presents labels in uppercase. Distinguish e.g. "Street
    // Photography" and "street_photography" without changing either URL.
    let mut titles: HashSet<_> = categories
        .iter()
        .map(|c| c["title"].as_str().expect("built-in title").to_uppercase())
        .collect();
    let mut folders = HashMap::new();
    for name in names {
        let id = route(&name);
        let base = title(&name);
        let mut label = base.clone();
        let mut suffix = 2;
        while !titles.insert(label.to_uppercase()) {
            label = format!("{base} ({suffix})");
            suffix += 1;
        }
        categories.push(json!({
            "id": id, "title": label, "layout": "featured", "photos": []
        }));
        folders.insert(id, name);
    }
    folders
}
