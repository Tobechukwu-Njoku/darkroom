//! Static documents. Only trusted styles, bundled viewer code and the constant ruleset are unescaped.
mod gallery;
mod seo;
mod social;

pub(crate) use gallery::{PhotoIndex, PublishedPhoto};
use maud::{DOCTYPE, Html, html};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    appearance::{Appearance, Palette},
    config::{PublicUrl, social_url},
    contact::{Fields, MAX_FAVOURITES, MAX_KEY, Selection},
    language::{ENGLISH, LANGUAGES, Language},
    pages::tile_path,
    placeholders,
};

const RULES: &str = r#"{"prerender":[{"where":{"selector_matches":"nav a:not([aria-current])"},"eagerness":"moderate"}]}"#;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

// Hash only public gallery markup, before shared-link autofocus and
// before either enhancement modifies the document.
fn gallery_revision(body: &str) -> String {
    let hash = Sha256::digest(body);
    format!("{:x}", axum::body::Bytes::copy_from_slice(&hash))
}

fn published_name(photo: &Value) -> Option<&str> {
    if !photo["photoId"].is_string() || photo["placeholder"] == true {
        return None;
    }
    text(photo, "src").split_once('?')?.0.rsplit('/').next()
}

/// Only customise unambiguous published entries. Keep repeated source IDs in their
/// original sequence so their numbered permalinks still identify the same shot.
pub(crate) fn organise_photos(category: &mut Value, appearance: &Appearance) {
    category
        .as_object_mut()
        .expect("validated category")
        .remove("coverIndex");
    let Some(choice) = appearance.galleries.get(text(category, "id")) else {
        return;
    };
    if choice.photo_order.is_empty() && choice.focal_points.is_empty() {
        return;
    }
    let photos = items(category, "photos");
    let mut names = std::collections::HashMap::new();
    let mut ids = std::collections::HashMap::new();
    for photo in photos {
        if let Some(name) = published_name(photo) {
            *names.entry(name).or_insert(0) += 1;
        }
        if let Some(id) = photo["photoId"].as_str() {
            *ids.entry(id).or_insert(0) += 1;
        }
    }
    let mut points = Vec::new();
    let mut indices = Vec::with_capacity(photos.len());
    for (i, photo) in photos.iter().enumerate() {
        let name = published_name(photo)
            .filter(|name| names[name] == 1 && ids[text(photo, "photoId")] == 1);
        if let Some(point) = name.and_then(|n| choice.focal_points.get(n)) {
            points.push((i, *point));
        }
        let rank = name.and_then(|n| choice.photo_order.get(n)).copied();
        indices.push((i, rank.unwrap_or(usize::MAX)));
    }
    for (i, [x, y]) in points {
        category["photos"][i]["cropStyle"] = format!("--focus:{x}% {y}%").into();
    }
    if choice.photo_order.is_empty() {
        return;
    }
    indices.sort_by_key(|&(_, rank)| rank);
    // Select before sorting so automatic cover ties and colours don't change.
    let photos = items(category, "photos");
    let Some(cover) = gallery_cover(category, choice.cover.as_deref()) else {
        return;
    };
    let index = indices
        .iter()
        .map(|&(i, _)| &photos[i])
        .position(|photo| std::ptr::eq(photo, cover))
        .expect("gallery cover");
    let photos = category["photos"].as_array_mut().expect("validated photos");
    *photos = indices.into_iter().map(|(i, _)| photos[i].take()).collect();
    category["coverIndex"] = index.into();
}

/// Prefer a unique published filename, then cover.jpg, then the best 3:2 fit.
fn gallery_cover<'a>(category: &'a Value, choice: Option<&str>) -> Option<&'a Value> {
    let photos = items(category, "photos");
    if let Some(index) = category["coverIndex"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
    {
        return photos.get(index);
    }
    let published = |photo: &Value| photo["photoId"].is_string() && photo["placeholder"] != true;
    let mut candidates = photos.iter().filter(|photo| published(photo));
    if let Some(name) = choice {
        let mut matches = candidates
            .clone()
            .filter(|photo| published_name(photo) == Some(name));
        if let Some(first) = matches.next()
            && matches.all(|other| other["photoId"] == first["photoId"])
        {
            return Some(first);
        }
    }
    if let Some(cover) = candidates.clone().find(|photo| photo["namedCover"] == true) {
        return Some(cover);
    }
    // Keep the demo's original cover when the entire gallery is placeholders.
    let first = candidates.next();
    photos
        .iter()
        .filter(|photo| first.is_none() || published(photo))
        .filter_map(|photo| {
            let w = photo["w"].as_f64()?;
            let h = photo["h"].as_f64()?;
            let ratio = w / h;
            (w > h).then_some((photo, (ratio / 1.5).max(1.5 / ratio)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(photo, _)| photo)
        .or(first)
        .or_else(|| photos.first())
}

// Always root-relative, even if an override supplies an absolute or network-path URL.
fn image_url(src: &str) -> String {
    if let Some(tile) = placeholders::by_path(src) {
        return tile_path(tile);
    }
    let Some(path) = crate::photos::image_path(src) else {
        return image_url(placeholders::PROFILE_TILE);
    };
    format!("/{path}")
}

fn picture(data: &Value, sizes: &str, fallback: &Html) -> Html {
    html! {
        picture {
            @for source in items(data,"sources") {
                source type=(text(source,"type")) srcset=(text(source,"srcset")) sizes=(sizes);
            }
            (fallback)
        }
    }
}

fn compatibility_source(data: &Value) -> Option<&Value> {
    // Only the verified library can populate sources, including on About.
    items(data, "sources")
        .iter()
        .find(|s| s["fallback"].is_string())
}

fn fallback(data: &Value, key: &str) -> String {
    if let Some(webp) = compatibility_source(data) {
        return text(webp, "fallback").to_owned();
    }
    let mut url = image_url(text(data, key));
    if !items(data, "sources").is_empty() {
        url.insert_str(url.find('?').expect("versioned photo") + 1, "original&");
    }
    url
}

pub(crate) struct Site<'a> {
    model: &'a Value,
    pub public_url: &'a PublicUrl,
    pub lang: &'static Language,
    pub galleries: Vec<&'a Value>,
    pub covers_home: bool,
    year: i32,
    appearance: &'a Appearance,
    css: Html,
}

impl<'a> Site<'a> {
    pub fn new(
        model: &'a Value,
        year: i32,
        public_url: &'a PublicUrl,
        appearance: &'a Appearance,
    ) -> Self {
        // Node preserves repeated GALLERIES entries in the model. A URL has just one destination.
        let mut seen = std::collections::HashSet::new();
        let mut galleries: Vec<_> = items(model, "categories")
            .iter()
            .filter(|c| seen.insert(text(c, "id")))
            .collect();
        if appearance.use_gallery_order {
            galleries.sort_by_key(|category| {
                appearance
                    .galleries
                    .get(text(category, "id"))
                    .map_or(usize::MAX, |g| g.rank)
            });
        }
        Self {
            model,
            public_url,
            lang: ENGLISH,
            covers_home: model["homeCovers"] == true && galleries.len() > 1,
            galleries,
            year,
            appearance,
            css: Html::from_already_escaped(appearance.stylesheet()),
        }
    }

    pub fn in_language(mut self, language: &'static Language) -> Self {
        self.lang = language;
        self
    }

    fn multilingual(&self) -> bool {
        self.model["multilingual"] == true
    }

    fn languages(&self, path: &str) -> Html {
        html! {
            nav.languages aria-label=(self.lang.switch_label) {
                @for language in &LANGUAGES {
                    a lang=(language.code) hreflang=(language.code) href=(language.url(path))
                        aria-current=[(language.code == self.lang.code).then_some("page")] {
                        (language.name)
                    }
                }
            }
        }
    }

    fn links(&self, active: &str, panels: bool) -> Html {
        let link = |id: &str, title: &str| {
            html! {
                li {
                    @if panels && matches!(id,"contact"|"about") && id != active {
                        button.nav__link type="button" popovertarget={"panel-" (id)} { (title) }
                    } @else {
                        a.nav__link href=(self.lang.url(id)) aria-current=[(id == active).then_some("page")] { (title) }
                    }
                }
            }
        };
        html! {
            ul.nav__list {
                @for category in &self.galleries { (link(text(category, "id"), self.lang.text(category, "title"))) }
                (link("about", self.lang.about))
                (link("contact", self.lang.contact))
            }
        }
    }

    fn cover<'b>(&self, category: &'b Value) -> Option<&'b Value> {
        let choice = self.appearance.galleries.get(text(category, "id"));
        gallery_cover(category, choice.and_then(|g| g.cover.as_deref()))
    }

    fn palette(&self, gallery: Option<&Value>) -> Palette {
        let tint = if self.appearance.automatic() {
            gallery
                .and_then(|gallery| self.cover(gallery))
                .and_then(|cover| serde_json::from_value(cover["tint"].clone()).ok())
        } else {
            None
        };
        self.appearance.palette(tint)
    }

    fn page(
        &self,
        id: &str,
        title: &str,
        gallery: Option<(&Value, Html)>,
        enquiry: Option<&str>,
        body: Html,
    ) -> Html {
        let name = self.lang.text(self.model, "name");
        let category = gallery.as_ref().map(|(data, _)| *data);
        let is_gallery = category.is_some();
        // An empty gallery can receive its first published photograph.
        let body = body.into_string();
        let revision = is_gallery.then(|| gallery_revision(&body));
        let palette = self.palette(category);
        let canonical = self.canonical(id);
        let description = self.description(id, title, category);
        let describe = seo::meta_text(&description);
        html! {
            (DOCTYPE)
            html lang=(self.lang.code) {
                head {
                    meta charset="utf-8";
                    meta name="viewport" content="width=device-width, initial-scale=1";
                    @if matches!(id, "contact" | "thanks") {
                        meta name="robots" content="noindex";
                    } @else {
                        @if describe { meta name="description" content=(&description); }
                        @if (is_gallery || id == "/") && self.public_url.configured() {
                            (self.preview(category, None, &canonical, &description))
                        } @else {
                            link rel="canonical" href=(&canonical);
                        }
                    }
                    meta name="theme-color" content=(palette.background);
                    title { (title) " · " (name) }
                    link rel="icon" type="image/png" href="/favicon.png";
                    link rel="apple-touch-icon" href="/favicon.png";
                    @for font in self.appearance.typography().fonts() {
                        link rel="preload" href=(font.path()) as="font" type="font/woff2" crossorigin;
                    }
                    @if let Some((_, hints)) = gallery { (hints) }
                    style {
                        (&self.css) (Html::from_already_escaped(palette.css))
                        @if self.multilingual() {
                            (Html::from_already_escaped_const(include_str!("../assets/languages.css")))
                        }
                    }
                    script type="speculationrules" { (Html::from_already_escaped_const(RULES)) }
                }
                body {
                    a.skip href="#page" { (self.lang.skip) }
                    div.ambient data-background=(self.appearance.background()) aria-hidden="true" {
                        span.blob.blob--1 {} span.blob.blob--2 {} span.blob.blob--3 {}
                    }
                    @if self.multilingual() {
                        @if let Some(key) = enquiry {
                            (self.languages(&format!("/contact?photo={key}")))
                        } @else {
                            (self.languages(id))
                        }
                    }
                    (self.header(id, is_gallery))
                    @if id!="about" {
                        // Keep focus inside the popover on backdrop presses in WebKit.
                        aside #panel-about popover tabindex="-1" aria-label=(self.lang.about) {
                            label.backdrop for="close-about" aria-hidden="true" {}
                            div.panel.glass {
                                (dismiss("panel-about",self.lang.close_about))
                                h2.intro__title { (self.lang.about) }
                                (self.profile())
                            }
                        }
                    }
                    @if id!="contact" {
                        div #panel-contact popover tabindex="-1" role="dialog" aria-label=(self.lang.contact) {
                            label.backdrop for="close-contact" aria-hidden="true" {}
                            div.panel.glass {
                                (dismiss("panel-contact",self.lang.close_contact))
                                h2.intro__title { (self.lang.hello) }
                                (self.form(&Fields::default(), [false; 3], None, None))
                                a href=(self.lang.url("/contact")) { (self.lang.contact_page) }
                            }
                        }
                    }
                    // A closed details after the viewer intercepts Chromium's
                    // Tab wrap after ArrowLeft, even with scripting off.
                    @if is_gallery { (self.favourites()) }
                    main.page #page tabindex="-1" itemscope[is_gallery]
                        itemtype=[is_gallery.then_some("https://schema.org/ImageGallery")]
                        data-revision=[revision] {
                        @if is_gallery {
                            @if seo::meta_text(title) { meta itemprop="name" content=(title); }
                            @if describe { meta itemprop="description" content=(&description); }
                            link itemprop="url" href=(&canonical);
                        }
                        // The same Maud HTML passed to page, unchanged after hashing.
                        (Html::from_already_escaped(body))
                        @if is_gallery {
                            script { (Html::from_already_escaped_const(include_str!("../assets/viewer.js"))) }
                        }
                    }
                    footer.site-footer {
                        span { "© " (self.year) " " (name) }
                        a href=(self.lang.url("/sitemap")) { (self.lang.sitemap) }
                        span { (self.lang.rights) }
                    }
                    @if is_gallery {
                        script { (Html::from_already_escaped_const(include_str!("../assets/favourites.js"))) }
                    }
                }
            }
        }
    }

    fn header(&self, id: &str, viewer: bool) -> Html {
        let name = self.lang.text(self.model, "name");
        let slogan = self.lang.text(self.model, "slogan");
        html! {
            header.site-header {
                div.site-header__glass.glass {
                    a.brand href=(self.lang.url("/")) aria-current=[(id == "/").then_some("page")] {
                        @if let Some(logo) = &self.appearance.logo {
                            img.brand__logo src=(&logo.path) alt="";
                        }
                        span.brand__name { (name) }
                        @if !slogan.is_empty() { span.brand__slogan { (slogan) } }
                    }
                    @if viewer { (self.favourites_button()) }
                    nav aria-label=(self.lang.galleries) {
                        (self.links(id,true))
                        button.menu type="button" popovertarget="menu" aria-label=(self.lang.open_nav) {
                            svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true"
                                stroke="currentColor" stroke-width="2" stroke-linecap="round" {
                                path d="M2 4H18M2 10H18M2 16H18" {}
                            }
                        }
                        div #menu popover tabindex="-1" {
                            label.backdrop for="close-menu" aria-hidden="true" {}
                            div.glass {
                                (dismiss("menu",self.lang.close_nav))
                                // Nested popovers can lose the invoking link on Escape.
                                (self.links(id,false))
                            }
                        }
                    }
                }
            }
            @if self.appearance.background() != "still" {
                label.motion-toggle {
                    input type="checkbox" autocomplete="off";
                    (self.lang.pause_background)
                }
            }
        }
    }

    fn favourites_button(&self) -> Html {
        html! {
            button #show-favourites hidden type="button" aria-haspopup="dialog" {
                (heart())
                span { (self.lang.favourites) }
                span.count {}
            }
        }
    }

    fn favourites(&self) -> Html {
        html! {
            dialog.panel.glass #favourites aria-labelledby="favourites-title"
                data-limit=(MAX_FAVOURITES) data-key-limit=(MAX_KEY)
                data-item=(self.lang.favourite) data-remove=(self.lang.remove)
                data-remove-item=(self.lang.remove_favourite)
                data-saved=(self.lang.saved) data-removed=(self.lang.removed)
                data-full=(self.lang.favourites_full) data-failure=(self.lang.storage_error)
                data-empty=(self.lang.favourites_empty) data-count=(self.lang.favourites_count) {
                button.close type="button" aria-label=(self.lang.close_favourites) autofocus {}
                h2 #favourites-title { (self.lang.favourites) }
                p role="status" {}
                ol {}
                button.clear type="button" { (self.lang.clear) }
                details {
                    summary { (self.lang.ask) }
                    (self.form(&Fields::default(), [false; 3], None, Some(html! {
                        p { (self.lang.send_together) }
                    })))
                }
            }
        }
    }

    pub fn gallery(&self, index: usize, category: &Value, published: &mut PhotoIndex) -> Html {
        let title = self.lang.text(category, "title");
        let tagline = self.lang.text(category, "tagline");
        let introduction = self.lang.text(category, "folderIntroduction");
        let (preload, gallery) = gallery::render(category, self, index, published);
        self.page(
            text(category, "id"),
            title,
            Some((category, preload)),
            None,
            html! {
                header.intro {
                    div.intro__index { (format!("{:02} / {:02}", index + 1, self.galleries.len())) }
                    h1.intro__title { (title) }
                    @if !tagline.is_empty() { p.intro__tagline { "“" (tagline) "”" } }
                    @if !introduction.is_empty() { p.intro__description { (introduction) } }
                    @if items(category, "photos").is_empty() {
                        p { (self.lang.empty) }
                    }
                }
                (gallery)
            },
        )
    }

    pub fn about(&self) -> Html {
        self.page(
            "about",
            self.lang.about,
            None,
            None,
            html! {
                article.panel.glass { h1.intro__title { (self.lang.about) } (self.profile()) }
            },
        )
    }

    fn profile(&self) -> Html {
        let about = &self.model["about"];
        let mut socials = items(self.model, "socials")
            .iter()
            .filter_map(|social| {
                let kind = text(social, "type");
                social_url(kind, text(social, "url")).map(|url| (kind, url))
            })
            .peekable();
        html! {
            (picture(about, "160px", &html! {
            img.portrait loading="lazy" src=(fallback(about, "photo")) alt=(self.lang.portrait)
                style=[about["h"].as_u64().map(|_| "height:auto")] width=[about["w"].as_u64()] height=[about["h"].as_u64()];
            }))
            h2 { (self.lang.text(self.model, "name")) }
            p { (self.lang.text(about, "location")) }
            p.bio { (self.lang.text(about, "bio")) }
            @if socials.peek().is_some() {
                ul.socials role="list" {
                    @for (kind, url) in socials {
                        li { (social::link(kind, &url)) }
                    }
                }
            }
            a href=(self.lang.url("/contact")) { (self.lang.contact_me) }
        }
    }

    pub fn contact(&self) -> Html {
        self.contact_form(&Fields::default(), [false; 3], None, &[])
    }

    pub fn contact_form(
        &self,
        fields: &Fields,
        invalid: [bool; 3],
        error: Option<&str>,
        photos: &[(&String, &PublishedPhoto)],
    ) -> Html {
        let multiple = matches!(fields.selection, Selection::Favourites(_));
        let partial = !photos.is_empty() && photos.len() < fields.selection.keys().len();
        // Autofocus can scroll past a long list of previews. Announce a changed
        // selection in the focused summary, or above the previews when unfocused.
        let focus_warning = partial && self.multilingual() && error.is_some();
        let preview = (!photos.is_empty()).then(|| html! {
            @if partial && !focus_warning {
                p.errors role="alert" { (self.lang.partial_favourites) }
            }
            @for (key, photo) in photos {
                @let gallery = self.galleries[photo.gallery];
                @let data = &gallery["photos"][photo.index];
                @let content = self.lang.photo_text(data);
                input type="hidden" name=(if multiple { "favourite" } else { "photo" }) value=(key);
                a.enquiry href=(self.lang.url(&photo.link)) {
                    (picture(data, "80px", &html! {
                        img src=(fallback(data, "src")) alt=(if content["contextualAlt"] == true { "" } else { text(content, "alt") });
                    }))
                    span { (self.lang.text(gallery, "title")) " · " (self.lang.photo) " " (photo.index + 1) }
                }
            }
        });
        let summary = error.map(|error| html! {
            @let [name, email, message] = invalid;
            ul.errors role="alert" tabindex=[self.multilingual().then_some("-1")] autofocus[self.multilingual()]
                aria-labelledby=[focus_warning.then_some("selection-warning")] {
                @if focus_warning { li #selection-warning { (self.lang.partial_favourites) } }
                @if name { li #name-error { (self.lang.name_error) } }
                @if email { li #email-error { (self.lang.email_error) } }
                @if message { li #message-error { (self.lang.message_error) } }
                @if !name && !email && !message { li { (error) } }
            }
        });
        self.page(
            "contact",
            if preview.is_some() { self.lang.enquiry } else { self.lang.contact },
            None,
            match photos {
                [(key, _)] if !multiple => Some(key),
                _ => None,
            },
            html! {
                div.panel.glass {
                    h1.intro__title { @if preview.is_some() { (self.lang.enquiry) } @else { (self.lang.hello) } }
                    (self.form(fields, invalid, summary, preview))
                }
            },
        )
    }

    fn form(
        &self,
        fields: &Fields,
        [name, email, message]: [bool; 3],
        summary: Option<Html>,
        preview: Option<Html>,
    ) -> Html {
        let missing = !matches!(fields.selection, Selection::None) && preview.is_none();
        html! {
            // Browser validation bubbles follow the browser locale. Let the server
            // report errors in the visitor's chosen language, even without scripts.
            form action=(self.lang.url("/contact")) method="post" novalidate[self.multilingual()] {
                @if let Some(preview) = preview {
                    (preview)
                } @else if missing {
                    p.errors role="alert" {
                        @if matches!(fields.selection, Selection::Favourites(_)) {
                            (self.lang.missing_favourites)
                        } @else {
                            (self.lang.missing_photo)
                        }
                    }
                } @else {
                    p { (self.lang.contact_intro) }
                }
                @if let Some(summary) = summary { (summary) }
                fieldset {
                    label { (self.lang.visitor) input name="name" autocomplete="name" required maxlength="100"
                        value=(fields.name) aria-invalid=[name.then_some("true")] aria-describedby=[name.then_some("name-error")]; }
                    label { (self.lang.email) input type="email" name="email" autocomplete="email" required maxlength="200"
                        value=(fields.email) aria-invalid=[email.then_some("true")] aria-describedby=[email.then_some("email-error")]; }
                    label { (self.lang.message) textarea name="message" rows="4" required maxlength="5000"
                        aria-invalid=[message.then_some("true")] aria-describedby=[message.then_some("message-error")] {
                        // HTML drops a leading newline immediately after the opening tag.
                        @if fields.message.starts_with(['\r', '\n']) { "\n" }
                        (fields.message)
                    } }
                    input hidden name="company" tabindex="-1" autocomplete="off" aria-hidden="true";
                    button type="submit" {
                        @if missing { (self.lang.without_photo) }
                        @else if matches!(fields.selection, Selection::Favourites(_)) {
                            (self.lang.with_photos)
                        }
                        @else { (self.lang.send) }
                    }
                }
            }
        }
    }

    pub fn thanks(&self) -> Html {
        self.page(
            "thanks",
            self.lang.thanks,
            None,
            None,
            html! {
                article.panel.glass {
                    h1.intro__title { (self.lang.thanks) }
                    p { (self.lang.confirmation) }
                    a href=(self.lang.url("/")) { (self.lang.back) }
                }
            },
        )
    }

    fn covers(&self) -> Html {
        let pair = self.covers_home && self.galleries.len() == 2;
        let sizes = if pair {
            "(min-width: 1280px) 588px, (min-width: 600px) 47vw, 94vw"
        } else {
            "(min-width: 1280px) 384px, (min-width: 960px) 31vw, (min-width: 600px) 47vw, 94vw"
        };
        html! {
            ul.covers.covers--pair[pair] role="list" {
                @for category in &self.galleries {
                    @let id = text(category, "id");
                    @let title = self.lang.text(category, "title").trim();
                    li {
                        a.cover href=(self.lang.url(id)) {
                            @if let Some(photo) = self.cover(category) {
                                (picture(photo, sizes, &html! {
                                    img loading="lazy" decoding="async" src=(fallback(photo, "src"))
                                        alt="" width=(photo["w"]) height=(photo["h"]) style=[photo["cropStyle"].as_str()];
                                }))
                                @if self.model["markPlaceholders"] == true && photo["placeholder"] == true {
                                    span.ph__tag { (self.lang.placeholder) }
                                }
                            } @else {
                                span.cover__empty { (self.lang.empty) }
                            }
                            span { (if title.is_empty() { id } else { title }) }
                        }
                    }
                }
            }
        }
    }

    pub fn home(&self) -> Html {
        self.page(
            "/",
            self.lang.galleries,
            None,
            None,
            html! {
                section.home {
                    h1.intro__title { (self.lang.galleries) }
                    (self.covers())
                }
            },
        )
    }

    pub fn sitemap(&self) -> Html {
        self.page(
            "sitemap",
            self.lang.sitemap,
            None,
            None,
            html! {
                section.site-map {
                    h1.intro__title { (self.lang.sitemap) }
                    (self.covers())
                    ul.nav__list {
                        @if self.covers_home {
                            li { a.nav__link href=(self.lang.url("/")) { (self.lang.home) } }
                        }
                        li { a.nav__link href=(self.lang.url("/about")) { (self.lang.about) } }
                        li { a.nav__link href=(self.lang.url("/contact")) { (self.lang.contact) } }
                    }
                }
            },
        )
    }
}

fn heart() -> Html {
    html! {
        svg width="22" height="22" viewBox="0 0 24 24" aria-hidden="true" fill="none"
            stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" {
            path d="M12 21 3.6 12.5C-1.5 7.2 5.4-.7 12 6.1 18.6-.7 25.5 7.2 20.4 12.5Z" {}
        }
    }
}

fn dismiss(id: &str, label: &str) -> Html {
    html! {
        button.close id={"close-" (id.strip_prefix("panel-").unwrap_or(id))}
            type="button" popovertarget=(id) popovertargetaction="hide" aria-label=(label) autofocus {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn covers_follow_crop_fit_then_gallery_order() {
        let category = json!({"photos":[
            {"w":70,"h":100}, {"w":400,"h":100}, {"w":160,"h":100}, {"w":320,"h":200}
        ]});
        assert_eq!(gallery_cover(&category, None), Some(&category["photos"][2]));
        let portraits = json!({"photos":[{"w":50,"h":100}, {"w":90,"h":100}, {"w":100,"h":100}]});
        assert_eq!(
            gallery_cover(&portraits, None),
            Some(&portraits["photos"][0])
        );
        assert_eq!(gallery_cover(&json!({"photos":[]}), None), None);
    }

    #[test]
    fn automatic_theme_uses_the_named_cover_tint() {
        let mut env = crate::jsenv::Env::empty();
        env.set("THEME", "auto");
        let appearance = Appearance::from_env(&env);
        let mut gallery = json!({"photos":[
            {"w":150,"h":100,"photoId":"one","tint":[0,0,255]},
            {"w":100,"h":150,"photoId":"two","namedCover":true,"tint":[255,0,0]}
        ]});
        let public_url = PublicUrl::default();
        let site = Site::new(&Value::Null, 2026, &public_url, &appearance);
        for (placeholder, tint) in [(false, [255, 0, 0]), (true, [0, 0, 255])] {
            gallery["photos"][1]["placeholder"] = json!(placeholder);
            assert_eq!(
                site.palette(Some(&gallery)).background,
                appearance.palette(Some(tint)).background
            );
        }
    }

    #[test]
    fn organiser_skips_ambiguous_and_unpublished_photo_names() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("appearance.json"),
            r#"{"galleries":[{"id":"film","photoOrder":["x.jpg","y.jpg","z.jpg","a.jpg","b.jpg"],
                "focalPoints":{"x.jpg":[0,1],"y.jpg":[2,3],"z.jpg":[4,5],"a.jpg":[6,7],"b.jpg":[0,100]}}]}"#,
        )?;
        let mut appearance = Appearance::default();
        appearance.load(dir.path())?;
        let mut gallery = json!({"id":"film","coverIndex":4,"photos":[
            {"src":"images/a/first.jpg?v=1","photoId":"first"},
            {"src":"images/a/x.jpg?v=1","photoId":"one"},
            {"src":"images/b/x.jpg?v=2","photoId":"two"},
            {"src":"images/a/y.jpg?v=3","photoId":"three","placeholder":true},
            {"src":"images/a/z.jpg?v=4"},
            {"src":"images/a/a.jpg?v=5","photoId":"repeat"},
            {"src":"images/b/alias.jpg?v=5","photoId":"repeat"},
            {"src":"images/a/b.jpg?v=6","photoId":"last"}
        ]});
        let mut expected = gallery["photos"].clone();
        expected.as_array_mut().expect("photos").rotate_right(1);
        expected[0]["cropStyle"] = json!("--focus:0% 100%");
        organise_photos(&mut gallery, &appearance);
        assert_eq!(gallery["photos"], expected);
        assert_eq!(gallery_cover(&gallery, None), Some(&expected[1]));
        Ok(())
    }

    #[test]
    fn organiser_tint_uses_only_a_unique_published_choice() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("appearance.json"),
            r#"{"theme":"auto","galleries":[{"id":"film","cover":"my #1.jpg"}]}"#,
        )?;
        let mut appearance = Appearance::default();
        appearance.load(dir.path())?;
        let public_url = PublicUrl::default();
        let site = Site::new(&Value::Null, 2026, &public_url, &appearance);
        let mut gallery = json!({"id":"film","photos":[
            {"photoId":"named","namedCover":true,"tint":[255,0,0]},
            {"src":"images/a/my%20%231.jpg?v=1","photoId":"one","tint":[0,0,255]}
        ]});
        assert_eq!(
            site.palette(Some(&gallery)).background,
            appearance.palette(Some([0, 0, 255])).background
        );
        gallery["photos"]
            .as_array_mut()
            .expect("photos")
            .push(json!({"src":"images/b/my%20%231.jpg?v=2","photoId":"two"}));
        assert_eq!(
            site.palette(Some(&gallery)).background,
            appearance.palette(Some([255, 0, 0])).background
        );
        Ok(())
    }

    #[test]
    fn site_map_uses_published_links_and_responsive_cover_only() {
        let model = json!({"categories":[
            {"id":"winter","title":"Snow & ice","photos":[]},
            {"id":"autumn","title":"Leaves","photos":[
                {"src":"images/autumn/tree.jpg?v=1","w":600,"h":900},
                {"src":"images/autumn/wood.jpg?v=2","w":900,"h":600,
                 "sources":[{"type":"image/webp","srcset":"/small.webp 480w"}]}
            ]},
            {"id":"winter","title":"Repeat","photos":[]}
        ]});
        let public_url = PublicUrl::default();
        let html = Site::new(&model, 2026, &public_url, &Appearance::default())
            .sitemap()
            .into_string();
        let (_, body) = html.split_once("<main").expect("main");
        let (main, _) = body.split_once("</main>").expect("end main");
        let (winter, rest) = main.split_once("href=\"/autumn\"").expect("second gallery");
        assert!(winter.contains("href=\"/winter\""));
        assert!(winter.contains("Snow &amp; ice"));
        assert!(winter.contains("No photos yet"));
        assert!(!winter.contains("<img"));
        assert!(!main.contains("Repeat"));
        assert_eq!(main.matches("<img").count(), 1);
        assert!(rest.contains("srcset=\"/small.webp 480w\" sizes="));
        assert!(rest.contains("loading=\"lazy\""));
        assert!(rest.contains("wood.jpg?original&amp;v=2"));
        assert!(rest.contains("alt=\"\""));
        assert!(rest.contains("href=\"/about\""));
        assert!(rest.contains("href=\"/contact\""));
    }
}
