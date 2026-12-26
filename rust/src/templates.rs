//! Static documents. Only bundled CSS, favourites code and the constant ruleset are unescaped.
mod gallery;
mod social;

pub(crate) use gallery::{PhotoIndex, PublishedPhoto};
use maud::{DOCTYPE, Html, html};
use serde_json::Value;

use crate::{
    config::social_url,
    contact::{Fields, MAX_FAVOURITES, MAX_KEY, Selection},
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

fn original(data: &Value, key: &str) -> String {
    let mut url = image_url(text(data, key));
    if !items(data, "sources").is_empty() {
        url.insert_str(url.find('?').expect("versioned photo") + 1, "original&");
    }
    url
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

    fn links(&self, active: &str, panels: bool) -> Html {
        let link = |id: &str, title: &str| {
            html! {
                li {
                    @if panels && matches!(id,"contact"|"about") && id != active {
                        button.nav__link type="button" popovertarget={"panel-" (id)} { (title) }
                    } @else {
                        a.nav__link href={"/" (id)} aria-current=[(id == active).then_some("page")] { (title) }
                    }
                }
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

    fn page(&self, id: &str, title: &str, preload: Option<Html>, body: &Html) -> Html {
        let name = text(self.model, "name");
        let slogan = text(self.model, "slogan");
        let gallery = preload.is_some();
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
                    @if let Some(hints) = preload { (hints) }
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
                            @if gallery {
                                button #show-favourites hidden type="button" aria-haspopup="dialog" {
                                    (heart())
                                    span { "Favourites" }
                                    span.count {}
                                }
                            }
                            nav aria-label="Galleries" {
                                (self.links(id,true))
                                button.menu type="button" popovertarget="menu" aria-label="Open navigation" { "☰" }
                                div #menu popover tabindex="-1" {
                                    label.backdrop for="close-menu" aria-hidden="true" {}
                                    div.glass {
                                        (dismiss("menu","Close navigation"))
                                        // Nested popovers can lose the invoking link on Escape.
                                        (self.links(id,false))
                                    }
                                }
                            }
                        }
                    }
                    @if id!="about" {
                        // Keep focus inside the popover on backdrop presses in WebKit.
                        aside #panel-about popover tabindex="-1" aria-label="About" {
                            label.backdrop for="close-about" aria-hidden="true" {}
                            div.panel.glass {
                                (dismiss("panel-about","Close About"))
                                h2.intro__title { "About" }
                                (self.profile())
                            }
                        }
                    }
                    @if id!="contact" {
                        div #panel-contact popover tabindex="-1" role="dialog" aria-label="Contact" {
                            label.backdrop for="close-contact" aria-hidden="true" {}
                            div.panel.glass {
                                (dismiss("panel-contact","Close contact form"))
                                h2.intro__title { "Say hello" }
                                (Self::form(&Fields::default(), [false; 3], None, None))
                                a href="/contact" { "Contact page" }
                            }
                        }
                    }
                    // A closed details after the viewer intercepts Chromium's
                    // Tab wrap after ArrowLeft, even with scripting off.
                    @if gallery { (Self::favourites()) }
                    main.page #page tabindex="-1" { (body) }
                    footer.site-footer {
                        span { "© " (self.year) " " (name) }
                        a href="/sitemap" { "Site map" }
                        span { "All photographs, all rights reserved" }
                    }
                    @if gallery {
                        script { (Html::from_already_escaped_const(include_str!("../assets/favourites.js"))) }
                    }
                }
            }
        }
    }

    fn favourites() -> Html {
        html! {
            dialog.panel.glass #favourites aria-labelledby="favourites-title"
                data-limit=(MAX_FAVOURITES) data-key-limit=(MAX_KEY) {
                button.close type="button" aria-label="Close favourites" autofocus {}
                h2 #favourites-title { "Favourites" }
                p role="status" {}
                ol {}
                button.clear type="button" { "Clear all" }
                details {
                    summary { "Enquire about favourites" }
                    (Self::form(&Fields::default(), [false; 3], None, Some(html! {
                        p { "Send all the photos listed above with one message." }
                    })))
                }
            }
        }
    }

    pub fn gallery(&self, index: usize, category: &Value, published: &mut PhotoIndex) -> Html {
        let title = text(category, "title");
        let tagline = text(category, "tagline");
        let (preload, gallery) = gallery::render(
            category,
            self.model["markPlaceholders"] == true,
            index,
            published,
        );
        self.page(
            text(category, "id"),
            title,
            Some(preload),
            &html! {
                header.intro {
                    div.intro__index { (format!("{:02} / {:02}", index + 1, self.galleries.len())) }
                    h1.intro__title { (title) }
                    @if !tagline.is_empty() { p.intro__tagline { "“" (tagline) "”" } }
                }
                (gallery)
            },
        )
    }

    pub fn about(&self) -> Html {
        self.page(
            "about",
            "About",
            None,
            &html! {
                article.panel.glass { h1.intro__title { "About" } (self.profile()) }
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
            img.portrait loading="lazy" src=(original(about, "photo")) alt="Portrait of the photographer"
                style=[about["h"].as_u64().map(|_| "height:auto")] width=[about["w"].as_u64()] height=[about["h"].as_u64()];
            }))
            h2 { (text(self.model, "name")) }
            p { (text(about, "location")) }
            p.bio { (text(about, "bio")) }
            @if socials.peek().is_some() {
                ul.socials role="list" {
                    @for (kind, url) in socials {
                        li { (social::link(kind, &url)) }
                    }
                }
            }
            a href="/contact" { "Contact me" }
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
        let preview = (!photos.is_empty()).then(|| html! {
            @if photos.len() < fields.selection.keys().len() {
                p.errors role="alert" {
                    "Some favourites are unavailable. Review the remaining photos before sending again."
                }
            }
            @for (key, photo) in photos {
                @let gallery = self.galleries[photo.gallery];
                @let data = &gallery["photos"][photo.index];
                input type="hidden" name=(if multiple { "favourite" } else { "photo" }) value=(key);
                a.enquiry href=(&photo.link) {
                    (picture(data, "80px", &html! {
                        img src=(original(data, "src")) alt=(text(data, "alt"));
                    }))
                    span { (text(gallery, "title")) " · Photo " (photo.index + 1) }
                }
            }
        });
        self.page(
            "contact",
            if preview.is_some() { "Photo enquiry" } else { "Contact" },
            None,
            &html! {
                div.panel.glass {
                    h1.intro__title { @if preview.is_some() { "Photo enquiry" } @else { "Say hello" } }
                    (Self::form(fields, invalid, error, preview))
                }
            },
        )
    }

    fn form(
        fields: &Fields,
        [name, email, message]: [bool; 3],
        error: Option<&str>,
        preview: Option<Html>,
    ) -> Html {
        let missing = !matches!(fields.selection, Selection::None) && preview.is_none();
        html! {
            form action="/contact" method="post" {
                @if let Some(preview) = preview {
                    (preview)
                } @else if missing {
                    p.errors role="alert" {
                        @if matches!(fields.selection, Selection::Favourites(_)) {
                            "These favourites are unavailable."
                        } @else {
                            "This photo is unavailable."
                        }
                        " You can still send a general message."
                    }
                } @else {
                    p { "Prints, commissions, collaborations, or just a kind word." }
                }
                @if let Some(error) = error {
                    ul.errors role="alert" {
                        @if name { li #name-error { "Enter your name." } }
                        @if email { li #email-error { "Enter a valid email address." } }
                        @if message { li #message-error { "Enter a message." } }
                        @if !name && !email && !message { li { (error) } }
                    }
                }
                fieldset {
                    label { "Name" input name="name" autocomplete="name" required maxlength="100"
                        value=(fields.name) aria-invalid=[name.then_some("true")] aria-describedby=[name.then_some("name-error")]; }
                    label { "Email" input type="email" name="email" autocomplete="email" required maxlength="200"
                        value=(fields.email) aria-invalid=[email.then_some("true")] aria-describedby=[email.then_some("email-error")]; }
                    label { "Message" textarea name="message" rows="4" required maxlength="5000"
                        aria-invalid=[message.then_some("true")] aria-describedby=[message.then_some("message-error")] {
                        // HTML drops a leading newline immediately after the opening tag.
                        @if fields.message.starts_with(['\r', '\n']) { "\n" }
                        (fields.message)
                    } }
                    input hidden name="company" tabindex="-1" autocomplete="off" aria-hidden="true";
                    button type="submit" {
                        @if missing { "Send without photo" }
                        @else if matches!(fields.selection, Selection::Favourites(_)) {
                            "Send with listed photos"
                        }
                        @else { "Send" }
                    }
                }
            }
        }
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
                section.panel.glass { h1.intro__title { "Site map" } (self.links("",false)) }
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
