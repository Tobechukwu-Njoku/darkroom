//! Search metadata uses the same galleries and verified files as the page snapshot.
use std::collections::HashSet;

use maud::{Html, html};
use serde_json::Value;

use super::{PublishedPhoto, Site, items, text};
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
    pub(crate) fn photo_preview(&self, photo: &PublishedPhoto, path: &str) -> Option<Html> {
        let gallery = self.galleries[photo.gallery];
        let selected = &gallery["photos"][photo.index];
        self.photo_url(selected)?;
        Some(self.preview(
            Some(gallery),
            Some(selected),
            &self.public_url.path(path),
            self.lang.text(gallery, "title"),
        ))
    }

    // Keep the preview short even when a photographer uses a long caption.
    // Check the final text against the script-free inventory's URL rules.
    fn preview_text(value: &str) -> Option<String> {
        let value = value.trim().chars().take(200).collect::<String>();
        (!value.is_empty() && meta_text(&value)).then_some(value)
    }

    fn preview_description(&self, selected: Option<&Value>, fallback: &str) -> Option<String> {
        selected
            .and_then(|photo| {
                let photo = self.lang.photo_text(photo);
                ["description", "caption", "alt"]
                    .into_iter()
                    .find_map(|key| Self::preview_text(text(photo, key)))
            })
            .or_else(|| Self::preview_text(fallback))
    }

    pub(super) fn preview(
        &self,
        gallery: Option<&Value>,
        selected: Option<&Value>,
        url: &str,
        description: &str,
    ) -> Html {
        let name = self.photographer().and_then(Self::preview_text);
        let mut title =
            Self::preview_text(gallery.map_or(self.lang.galleries, |g| self.lang.text(g, "title")))
                .unwrap_or_else(|| "Photography".into());
        if let Some(name) = &name {
            title.push_str(" · ");
            title.push_str(name);
        }
        let description = self.preview_description(selected, description);
        let published = |photo| Some((self.photo_url(photo)?, photo));
        let image = match gallery {
            Some(gallery) => selected.or_else(|| self.cover(gallery)).and_then(published),
            None => self
                .galleries
                .iter()
                .filter_map(|g| self.cover(g))
                .find_map(published),
        };
        html! {
            link rel="canonical" href=(url);
            meta property="og:type" content="website";
            meta property="og:url" content=(url);
            meta property="og:title" content=(&title);
            meta name="twitter:title" content=(&title);
            @if let Some(name) = name {
                meta property="og:site_name" content=(name);
            }
            @if let Some(description) = description {
                meta property="og:description" content=(&description);
                meta name="twitter:description" content=(description);
            }
            @if let Some((image, photo)) = image {
                meta property="og:image" content=(&image);
                meta name="twitter:card" content="summary_large_image";
                meta name="twitter:image" content=(image);
                @if let Some(alt) = Self::preview_text(text(self.lang.photo_text(photo), "alt")) {
                    meta property="og:image:alt" content=(&alt);
                    meta name="twitter:image:alt" content=(alt);
                }
            } @else {
                meta name="twitter:card" content="summary";
            }
        }
    }

    fn photographer(&self) -> Option<&str> {
        self.authored(self.model, "name")
            .filter(|name| *name != "[Your Name]")
    }

    fn authored<'a>(&self, data: &'a Value, key: &str) -> Option<&'a str> {
        let value = self.lang.text(data, key).trim();
        (!value.is_empty()).then_some(value)
    }

    pub(super) fn canonical(&self, id: &str) -> String {
        if !self.covers_home && self.galleries.first().is_some_and(|g| text(g, "id") == id) {
            self.public_url.path(&self.lang.url("/"))
        } else {
            self.public_url.path(&self.lang.url(id))
        }
    }

    pub(super) fn description(&self, id: &str, title: &str, gallery: Option<&Value>) -> String {
        let byline = self
            .photographer()
            .map_or_default(|name| format!(" by {name}"));
        if let Some(category) = gallery {
            if let Some(description) = self
                .authored(category, "description")
                .or_else(|| self.authored(category, "folderIntroduction"))
            {
                return description.to_owned();
            }
            let mut description = format!("{title} photography{byline}.");
            if let Some(line) = self
                .authored(category, "tagline")
                .or_else(|| self.authored(self.model, "slogan"))
            {
                description.push(' ');
                description.push_str(line);
            }
            return description;
        }
        match id {
            "about" => self
                .authored(&self.model["about"], "bio")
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
            "/" | "sitemap" => format!("Browse all photography galleries{byline}."),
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
        if let Some(webp) = super::compatibility_source(photo) {
            return Some(self.public_url.path(text(webp, "detail")));
        }
        let (file, _) = text(photo, "src").split_once('?')?;
        // A stable photo ID survives a watermark change. Give crawlers a
        // fresh URL when the appearance or protection policy changes.
        let mut path = format!("{file}?photo={id}");
        if let Some(mark) = self.appearance.copies().ok()?.id() {
            path.push_str("&mark=");
            path.push_str(mark);
        }
        Some(self.public_url.path(&path))
    }

    // Microdata attaches to the rendered figure without a second script block.
    pub(super) fn image_metadata(&self, photo: &Value, gallery_title: &str) -> Option<Html> {
        let url = self.photo_url(photo)?;
        // Supply exactly the translated text the share page would use,
        // including position labels that change after publication.
        let share = self.public_url.configured();
        let card = share.then(|| self.preview_description(Some(photo), gallery_title));
        let photo = self.lang.photo_text(photo);
        let alt = share.then(|| Self::preview_text(text(photo, "alt")));
        let description = nonempty(photo, "description").or_else(|| nonempty(photo, "alt"));
        Some(html! {
            link itemprop="contentUrl" href=(url)
                data-card-description=[card.flatten()] data-card-alt=[alt.flatten()];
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
        if self.covers_home {
            xml.push_str(&html! { url { loc { (self.canonical("/")) } } }.into_string());
        }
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
