//! Search metadata uses the same galleries and verified files as the page snapshot.
use std::collections::HashSet;

use maud::{Html, html};
use serde_json::Value;

use super::{Site, items, text};
use crate::config::DEFAULT_BIO;

fn nonempty<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    let value = text(data, key).trim();
    (!value.is_empty()).then_some(value)
}

// The script-free inventory rejects script URLs anywhere in meta content,
// even for inert properties. Leave such text in the visible page and alt.
pub(super) fn meta_text(value: &str) -> bool {
    let normalized = value.replace(['\t', '\n', '\r'], "").to_ascii_lowercase();
    !normalized.contains("javascript:")
        && !normalized
            .trim_start_matches(|c: char| c <= ' ')
            .starts_with("vbscript:")
}

impl Site<'_> {
    fn photographer(&self) -> Option<&str> {
        nonempty(self.model, "name").filter(|name| *name != "[Your Name]")
    }

    pub(super) fn canonical(&self, id: &str) -> String {
        // The first gallery, / and /index.html share a single document.
        if self.galleries.first().is_some_and(|g| text(g, "id") == id) {
            self.public_url.path("/")
        } else {
            self.public_url.path(id)
        }
    }

    pub(super) fn description(&self, id: &str, title: &str, gallery: Option<&Value>) -> String {
        let byline = self
            .photographer()
            .map_or_default(|name| format!(" by {name}"));
        if let Some(category) = gallery {
            if let Some(description) = nonempty(category, "description") {
                return description.to_owned();
            }
            let mut description = format!("{title} photography{byline}.");
            if let Some(line) =
                nonempty(category, "tagline").or_else(|| nonempty(self.model, "slogan"))
            {
                description.push(' ');
                description.push_str(line);
            }
            return description;
        }
        match id {
            "about" => nonempty(&self.model["about"], "bio")
                .filter(|bio| *bio != DEFAULT_BIO)
                .map_or_else(
                    || {
                        format!(
                            "About {}.",
                            self.photographer().unwrap_or("the photographer")
                        )
                    },
                    str::to_owned,
                ),
            "sitemap" => format!("Browse all photography galleries{byline}."),
            _ => String::new(),
        }
    }

    /// Only discovery sets photoId, normalising the path in the same step.
    /// Keep the source identity guard but drop editorial queries and fragments.
    pub(super) fn photo_url(&self, photo: &Value) -> Option<String> {
        if photo["placeholder"] == true {
            return None;
        }
        let id = photo["photoId"].as_str()?;
        let (file, _) = text(photo, "src").split_once('?')?;
        Some(self.public_url.path(&format!("{file}?photo={id}")))
    }

    // Microdata attaches to the rendered figure without a second script block.
    pub(super) fn image_metadata(&self, photo: &Value) -> Option<Html> {
        let url = self.photo_url(photo)?;
        let description = nonempty(photo, "description").or_else(|| nonempty(photo, "alt"));
        Some(html! {
            link itemprop="contentUrl" href=(url);
            @if let Some(description) = description.filter(|s| meta_text(s)) {
                meta itemprop="description" content=(description);
            }
            @if let Some(caption) = nonempty(photo, "caption").filter(|s| meta_text(s)) {
                meta itemprop="caption" content=(caption);
            }
            @if let Some(name) = self.photographer().filter(|name| meta_text(name)) {
                span hidden itemprop="creator" itemscope itemtype="https://schema.org/Person" {
                    meta itemprop="name" content=(name);
                }
            }
        })
    }

    pub(crate) fn sitemap_xml(&self) -> String {
        // Only encoded URLs go into XML. Maud escapes their text, just as in HTML.
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">"#,
        );
        for gallery in &self.galleries {
            let mut seen = HashSet::new();
            let images = items(gallery, "photos")
                .iter()
                .filter_map(|photo| self.photo_url(photo))
                .filter(|url| seen.insert(url.clone()))
                .take(1000);
            xml.push_str("<url>");
            xml.push_str(&html! { loc { (self.canonical(text(gallery, "id"))) } }.into_string());
            for image in images {
                xml.push_str("<image:image><image:loc>");
                xml.push_str(&html! { (image) }.into_string());
                xml.push_str("</image:loc></image:image>");
            }
            xml.push_str("</url>");
        }
        for id in ["about", "sitemap"] {
            xml.push_str(&html! { url { loc { (self.canonical(id)) } } }.into_string());
        }
        xml.push_str("</urlset>\n");
        xml
    }
}
