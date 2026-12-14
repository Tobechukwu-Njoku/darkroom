//! Static documents. The only unescaped strings are the bundled CSS and constant ruleset.
use maud::{DOCTYPE, Html, html};
use serde_json::Value;

use crate::{
    config::social_url,
    pages::{FONT_PATH, tile_path},
    placeholders,
};

const RULES: &str = r#"{"prerender":[{"where":{"selector_matches":"nav a:not([aria-current])"},"eagerness":"moderate"}]}"#;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

// Always root-relative, even if an override supplies an absolute or network-path URL.
fn image_url(src: &str) -> String {
    if let Some(tile) = placeholders::by_path(src) {
        return tile_path(tile);
    }
    let path = src.trim_start_matches('/');
    if path.is_empty() || path.contains(|c: char| c == '\\' || c.is_control() || c == ':') {
        return image_url(placeholders::PROFILE_TILE);
    }
    format!("/{path}")
}

pub(crate) struct Site<'a> {
    model: &'a Value,
    pub galleries: Vec<&'a Value>,
    year: i32,
    css: Html,
}

impl<'a> Site<'a> {
    pub fn new(model: &'a Value, year: i32) -> Self {
        // Node preserves repeated GALLERIES entries in the model. A URL has just one destination.
        let mut seen = std::collections::HashSet::new();
        let galleries = items(model, "categories")
            .iter()
            .filter(|c| seen.insert(text(c, "id")))
            .collect();
        Self {
            model,
            galleries,
            year,
            css: Html::from_already_escaped(
                include_str!("../assets/site.css").replace("@FONT@", &FONT_PATH),
            ),
        }
    }

    fn links(&self, active: &str) -> Html {
        let link = |id: &str, title: &str| {
            html! {
                li { a.nav__link href={"/" (id)} aria-current=[(id == active).then_some("page")] { (title) } }
            }
        };
        html! {
            ul.nav__list {
                @for category in &self.galleries { (link(text(category, "id"), text(category, "title"))) }
                (link("about", "About"))
                (link("contact", "Contact"))
            }
        }
    }

    fn page(&self, id: &str, title: &str, first: Option<&str>, body: &Html) -> Html {
        let name = text(self.model, "name");
        let slogan = text(self.model, "slogan");
        html! {
            (DOCTYPE)
            html lang="en" {
                head {
                    meta charset="utf-8";
                    meta name="viewport" content="width=device-width, initial-scale=1";
                    meta name="description" content={(name) " · " (title) " · Photography portfolio"};
                    meta name="theme-color" content="#060608";
                    title { (title) " · " (name) }
                    link rel="icon" type="image/png" href="/favicon.png";
                    link rel="apple-touch-icon" href="/favicon.png";
                    link rel="preload" href=(FONT_PATH.as_str()) as="font" type="font/woff2" crossorigin;
                    @if let Some(src) = first {
                        link rel="preload" as="image" href=(src) fetchpriority="high";
                    }
                    style { (&self.css) }
                    script type="speculationrules" { (Html::from_already_escaped_const(RULES)) }
                }
                body {
                    a.skip href="#page" { "Skip to content" }
                    div.ambient aria-hidden="true" {
                        span.blob.blob--1 {} span.blob.blob--2 {} span.blob.blob--3 {}
                    }
                    header.site-header {
                        div.site-header__glass.glass {
                            a.brand href="/" {
                                span.brand__name { (name) }
                                @if !slogan.is_empty() { span.brand__slogan { (slogan) } }
                            }
                            nav aria-label="Galleries" { (self.links(id)) }
                        }
                    }
                    main.page #page tabindex="-1" { (body) }
                    footer.site-footer {
                        span { "© " (self.year) " " (name) }
                        a href="/sitemap" { "Site map" }
                        span { "All photographs, all rights reserved" }
                    }
                }
            }
        }
    }

    pub fn gallery(&self, index: usize, category: &Value) -> Html {
        let title = text(category, "title");
        let tagline = text(category, "tagline");
        let photos = items(category, "photos");
        let first = photos.first().map(|photo| image_url(text(photo, "src")));
        self.page(text(category, "id"), title, first.as_deref(), &html! {
            header.intro {
                div.intro__index { (format!("{:02} / {:02}", index + 1, self.galleries.len())) }
                h1.intro__title { (title) }
                @if !tagline.is_empty() { p.intro__tagline { "“" (tagline) "”" } }
            }
            // One accessible photo list until the six layouts and viewer land.
            section.gallery aria-label={(title) " gallery"} {
                @for photo in photos {
                    figure.ph {
                        img loading="lazy" src=(image_url(text(photo, "src"))) alt=(text(photo, "alt"))
                            width=(photo["w"]) height=(photo["h"]);
                        @if self.model["markPlaceholders"] == true && photo["placeholder"] == true {
                            span.ph__tag { "Placeholder" }
                        }
                        @if let Some(caption) = photo["caption"].as_str() { figcaption { (caption) } }
                    }
                }
            }
        })
    }

    pub fn about(&self) -> Html {
        let about = &self.model["about"];
        self.page("about", "About", None, &html! {
            article.panel.glass {
                h1.intro__title { "About" }
                img.portrait loading="lazy" src=(image_url(text(about, "photo"))) alt="Portrait of the photographer"
                    style=[about["h"].as_u64().map(|_| "height:auto")] width=[about["w"].as_u64()] height=[about["h"].as_u64()];
                h2 { (text(self.model, "name")) }
                p { (text(about, "location")) }
                p.bio { (text(about, "bio")) }
                ul.socials {
                    @for social in items(self.model, "socials") {
                        @let kind = text(social, "type");
                        @if let Some(url) = social_url(kind, text(social, "url")) {
                            li { a href=(url) { (kind) } }
                        }
                    }
                }
                a href="/contact" { "Contact me" }
            }
        })
    }

    pub fn contact(&self) -> Html {
        self.page("contact", "Contact", None, &html! {
            form.panel.glass action="/contact" method="post" {
                h1.intro__title { "Say hello" }
                p { "Prints, commissions, collaborations, or just a kind word." }
                // Keep submission disabled until both validation and delivery are available.
                fieldset disabled {
                    label { "Name" input name="name" autocomplete="name" required; }
                    label { "Email" input type="email" name="email" autocomplete="email" required; }
                    label { "Message" textarea name="message" rows="4" required {} }
                    input hidden name="company" tabindex="-1" autocomplete="off" aria-hidden="true";
                    button type="submit" { "Send" }
                }
                p role="status" { "Message delivery is unavailable." }
            }
        })
    }

    pub fn thanks(&self) -> Html {
        self.page(
            "thanks",
            "Thank you",
            None,
            &html! {
                article.panel.glass {
                    h1.intro__title { "Thank you" }
                    p { "Your message is on its way. I’ll get back to you soon." }
                    a href="/" { "Back to the photographs" }
                }
            },
        )
    }

    pub fn sitemap(&self) -> Html {
        self.page(
            "sitemap",
            "Site map",
            None,
            &html! {
                section.panel.glass { h1.intro__title { "Site map" } (self.links("")) }
            },
        )
    }
}
