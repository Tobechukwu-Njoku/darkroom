//! Groups are contiguous slices. Photo numbers, links and viewer order always refer
//! to the original sequence, independent of the layout or viewport.
use maud::{Html, html};
use serde_json::Value;

use super::{Site, fallback, items, picture, text};
use crate::{language::Language, photos, placeholders};
use std::{cell::OnceCell, collections::HashMap};

// (minimum viewport width, CSS slot width), in ascending breakpoint order.
// Both the preload scanner and picture use the same computed geometry.
type Sizes = Vec<(u32, String)>;

// Use plain lengths for the preload scanner too. WebKit falls back to
// 100vw for nested min()/clamp() expressions inside sizes.
fn slot(percent: f64) -> String {
    format!("{:.4}vw", 0.94 * percent)
}

fn capped(mut slots: Vec<(u32, f64)>, cap: u32) -> Sizes {
    let percent = slots.last().expect("nonempty slots").1;
    let mut sizes: Sizes = slots.drain(..).map(|(min, p)| (min, slot(p))).collect();
    sizes.push((
        cap + 80,
        format!("{:.2}px", percent * f64::from(cap) / 100.),
    ));
    sizes
}

fn fixed(size: &str) -> Sizes {
    vec![(0, size.to_owned())]
}

fn media(sizes: &Sizes, i: usize) -> String {
    let min = sizes[i].0;
    match sizes.get(i + 1) {
        Some((max, _)) => format!("({min}px <= width < {max}px)"),
        None => format!("(min-width: {min}px)"),
    }
}

fn sizes_attr(sizes: &Sizes) -> String {
    sizes
        .iter()
        .rev()
        .map(|(min, size)| {
            if *min == 0 {
                size.clone()
            } else {
                format!("(min-width: {min}px) {size}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

mod book;

const PANORAMA_RATIO: f64 = 2.35;

// Use only the visible, orientation-corrected dimensions from discovery.
// A filename accent is specific to its layout, so leave flagged sets alone.
fn smart_layout(photos: &[Value]) -> Option<&'static str> {
    let count = photos.len();
    if count < 3 {
        return None;
    }
    let (mut portraits, mut landscapes, mut panoramas) = (0, 0, 0);
    for photo in photos {
        if ["placeholder", "full", "isolate", "feature"]
            .iter()
            .any(|&key| photo[key] == true)
        {
            return None;
        }
        let width = photo["w"].as_f64()?;
        let height = photo["h"].as_f64()?;
        if width <= 0. || height <= 0. {
            return None;
        }
        if width < height {
            portraits += 1;
        } else if width > height {
            landscapes += 1;
            if width / height >= PANORAMA_RATIO {
                panoramas += 1;
            }
        }
    }
    if panoramas >= count.div_ceil(3) || landscapes > count / 2 {
        Some("landscape")
    } else if portraits > count / 2 {
        Some("people")
    } else {
        Some("featured")
    }
}

// Indexed only while rendering published galleries. The two indices belong
// to this snapshot and are never accepted from a visitor.
#[derive(Clone, Debug)]
pub(crate) struct PublishedPhoto {
    pub download: photos::Download,
    pub link: String,
    pub file: String,
    pub(super) gallery: usize,
    pub index: usize,
}

pub(crate) type PhotoIndex = HashMap<String, PublishedPhoto>;

struct Photo<'a> {
    download: photos::Download,
    data: &'a Value,
    content: &'a Value,
    n: usize,
    id: String,
    ratio: f64,
    src: String,
    marked: bool,
    panorama: bool,
    share: bool,
    lang: &'static Language,
    metadata: Option<Html>,
    sizes: OnceCell<Sizes>,
}

impl<'a> Photo<'a> {
    fn new(
        data: &'a Value,
        index: usize,
        site: &Site<'_>,
        seen: &mut HashMap<String, usize>,
    ) -> Self {
        let ratio = data["w"].as_f64().unwrap_or(1.) / data["h"].as_f64().unwrap_or(1.);
        // Count repeats of the same source only, so inserting another
        // photograph cannot shift its ID.
        let key = photos::photo_id(data);
        let occurrence = seen.entry(key.clone()).or_default();
        *occurrence += 1;
        let id = if *occurrence == 1 {
            format!("photo-{key}")
        } else {
            format!("photo-{key}-{occurrence}")
        };
        let metadata = site.image_metadata(data);
        Self {
            download: match data["download"].as_str() {
                Some("original") => photos::Download::Original,
                Some("web") => photos::Download::Web,
                _ => photos::Download::Off,
            },
            data,
            content: site.lang.photo_text(data),
            n: index + 1,
            id,
            ratio,
            src: fallback(data, "src"),
            sizes: OnceCell::new(),
            marked: site.model["markPlaceholders"] == true && data["placeholder"] == true,
            panorama: site.model["mobilePanorama"] == true && ratio >= PANORAMA_RATIO,
            lang: site.lang,
            share: site.public_url.configured() && metadata.is_some(),
            metadata,
        }
    }

    fn tile(&self, style: &str, numbered: bool, sizes: Sizes) -> Html {
        // WebKit can fetch a preloaded lazy image twice.
        let hinted = self.n == 1;
        let loading = if hinted { "eager" } else { "lazy" };
        // Cover scales the whole source to the crop height. Account for the
        // invisible sides in both the picture and the first tile's preload.
        let sizes = if self.panorama {
            fixed(&format!(
                "(width < 700px) and (orientation: portrait) {:.4}vw, {}",
                94. * self.ratio / 1.5,
                sizes_attr(&sizes)
            ))
        } else {
            sizes
        };
        let attr = sizes_attr(&sizes);
        self.sizes.set(sizes).expect("one tile per photo");
        let alt = text(self.content, "alt");
        let contextual = self.content["contextualAlt"] == true;
        let caption = text(self.content, "caption");
        let image = self.metadata.is_some();
        html! {
            figure.ph.panorama[self.panorama] style={"--r:" (self.ratio) ";" (style)}
                itemprop=[image.then_some("image")] itemscope[image]
                itemtype=[image.then_some("https://schema.org/ImageObject")] {
                @if let Some(metadata) = &self.metadata { (metadata) }
                a.frame id={"tile-" (self.n)} href={"#" (&self.id)}
                    aria-label={
                        @if contextual {
                            @if self.panorama { (self.lang.panorama) ", " } @else { (self.lang.view) " " }
                            (alt)
                        } @else {
                            @if self.panorama { (self.lang.panorama) " " } @else { (self.lang.view_photo) " " }
                            (self.n) @if !alt.is_empty() { ", " (alt) }
                        }
                    } {
                    (picture(self.data, &attr, &html! {
                        img loading=(loading) src=(&self.src) alt=(alt) width=(self.data["w"]) height=(self.data["h"])
                            style=[self.data["cropStyle"].as_str().filter(|_| self.panorama)];
                    }))
                    @if self.marked { span.ph__tag { (self.lang.placeholder) } }
                }
                @if numbered { span.num aria-hidden="true" { (format!("{:02}", self.n)) } }
                @if !caption.is_empty() { figcaption { (caption) } }
            }
        }
    }

    fn publish(&self, id: &str, gallery: usize, published: &mut PhotoIndex) -> Option<String> {
        let src = text(self.data, "src");
        if !self.data["photoId"].is_string() && placeholders::by_path(src).is_none() {
            return None;
        }
        let key = format!("{id}.{}", self.id);
        published.insert(
            key.clone(),
            PublishedPhoto {
                download: self.download,
                link: format!("/{id}#{}", self.id),
                file: src.split('?').next().expect("source").to_owned(),
                gallery,
                index: self.n - 1,
            },
        );
        Some(key)
    }

    fn actions(&self, site: &Site<'_>, gallery: &str, enquiry: Option<&str>) -> Html {
        let permalink = if self.share {
            format!("/photo/{gallery}.{}#{}", self.id, self.id)
        } else {
            format!("/{gallery}#{}", self.id)
        };
        html! {
            div.photo-actions {
                a.permalink href=(self.lang.url(&permalink)) {
                    svg width="16" height="16" viewBox="0 0 24 24" fill="none"
                        stroke="currentColor" stroke-width="2" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true" {
                        path d="M12 15V3m-5 5 5-5 5 5M4 12v9h16v-9" {}
                    }
                    (self.lang.viewer.share)
                }
                span.share-status role="status" {}
                @if let Some(key) = enquiry {
                    a.enquire href=(self.lang.url(&format!("/contact?photo={key}"))) { (self.lang.viewer.enquire) }
                    @if let Some(mode) = self.download.segment() {
                        @let label = if self.download == photos::Download::Original {
                            self.lang.download_original
                        } else {
                            self.lang.download_web
                        };
                        a.download href={"/download/" (mode) "/" (key)} download lang=(self.lang.code)
                            aria-label=(label) title=(label) {
                            svg width="20" height="20" viewBox="0 0 24 24" fill="none"
                                stroke="currentColor" stroke-width="2" stroke-linecap="round"
                                stroke-linejoin="round" aria-hidden="true" {
                                path d="M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5" {}
                            }
                        }
                    }
                    @if key.len() <= crate::contact::MAX_KEY {
                        @let lang = site.multilingual().then_some(self.lang.code);
                        button.favourite hidden type="button" data-key=(key) lang=[lang]
                            aria-label=(self.lang.favourite_photo) aria-pressed="false" title=(self.lang.favourite) {
                            (super::heart())
                        }
                        span.saved role="status" lang=[lang] {}
                    }
                }
                @if site.multilingual() {
                    details.photo-language lang=(self.lang.code) {
                        summary aria-label={(self.lang.switch_label) " · " (self.lang.name)} { (self.lang.code) }
                        (site.languages(&permalink))
                    }
                }
            }
        }
    }

    fn shot(&self, site: &Site<'_>, gallery: &str, photos: &[Self], enquiry: Option<&str>) -> Html {
        let count = photos.len();
        let n = self.n;
        let position = self.lang.photo_position(n, count, "");
        // Focus lands on the group. Keep its position on the image for
        // favourites, but announce the contextual label only on the group.
        let contextual = self.content["contextualAlt"] == true;
        let (group, alt) = if contextual {
            (text(self.content, "alt"), position.as_str())
        } else {
            (position.as_str(), text(self.content, "alt"))
        };
        let prev = &photos[if n == 1 { count - 1 } else { n - 2 }];
        let next = &photos[n % count];
        let caption = text(self.content, "caption");
        let settings = text(self.data, "viewerExif");
        let description = text(self.content, "viewerDescription");
        let copyright = text(self.data, "copyright").trim();
        let has_text = !caption.is_empty() || !description.is_empty() || !copyright.is_empty();
        // Several gallery slots can share one SVG. Only its painted area
        // should intercept taps in the viewer.
        let ratio = placeholders::by_path(text(self.data, "src")).map_or(self.ratio, |tile| {
            let (w, h) = tile.dimensions;
            f64::from(w) / f64::from(h)
        });
        // Browsers disable native lazy loading when scripting is off.
        // Share the tile request in that case, upgrading via CSS on open.
        let sizes = sizes_attr(self.sizes.get().expect("rendered tile"));
        let viewer = format!("(scripting: enabled) 100vw, {sizes}");
        let sources = items(self.data, "sources");
        // The fallback src identifies the versioned original or WebP. Only
        // discovered photos with responsive alternatives can upgrade.
        let zoom = self.data["originalBytes"]
            .as_u64()
            .filter(|_| !sources.is_empty())
            .map(|bytes| format!("{} {} {bytes}", self.data["w"], self.data["h"]));
        let detail = sources.first().map(|first| {
            let url = text(first, "detail");
            if sources.iter().all(|s| text(s, "detail") == url) {
                format!("--detail:url(\"{url}\")")
            } else {
                let choices = sources
                    .iter()
                    .map(|s| {
                        format!(
                            "url(\"{}\") type(\"{}\")",
                            text(s, "detail"),
                            text(s, "type")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!("--detail:image-set({choices})")
            }
        });
        html! {
            div.shot id=(&self.id) tabindex="-1" role="group" aria-label=(group) style={"--r:" (ratio)} {
                span.shot-alias id={"shot-" (n)} tabindex="-1" {}
                a.close href={"#tile-" (n)} aria-label=(self.lang.viewer.close) {
                    span.backdrop {}
                }
                (picture(self.data, &viewer, &html! {
                    img loading="lazy" fetchpriority="low" style=[detail] data-zoom=[zoom] src=(&self.src) alt=(alt)
                        aria-hidden=[contextual.then_some("true")];
                }))
                div.controls {
                    @if count > 1 {
                        a.prev href={"#" (&prev.id)} aria-label=(self.lang.viewer.previous) { (chevron()) }
                    }
                    div.legend {
                        span aria-hidden=[contextual.then_some("true")] { (n) " / " (count) }
                        @if has_text || !settings.is_empty() {
                            p tabindex=[has_text.then_some("0")] {
                                (caption)
                                @if !description.is_empty() {
                                    @if !caption.is_empty() { br; }
                                    (description)
                                }
                                @if !copyright.is_empty() {
                                    @if !caption.is_empty() || !description.is_empty() { br; }
                                    span.copyright { (self.lang.viewer.copyright) " · " (copyright) }
                                }
                                @if !settings.is_empty() { span.exif lang=[self.lang.fallback()] { (settings) } }
                            }
                        }
                    }
                    @if count > 1 {
                        a.next href={"#" (&next.id)} aria-label=(self.lang.viewer.next) { (chevron()) }
                    }
                    (self.actions(site, gallery, enquiry))
                }
            }
        }
    }
}

fn chevron() -> Html {
    html! {
        svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true" fill="none"
            stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" {
            path d="M6 2 14 10 6 18" {}
        }
    }
}

pub(super) fn render(
    category: &Value,
    site: &Site<'_>,
    gallery: usize,
    published: &mut PhotoIndex,
) -> (Html, Html) {
    let mut seen = HashMap::new();
    let photos: Vec<_> = items(category, "photos")
        .iter()
        .enumerate()
        .map(|(i, p)| Photo::new(p, i, site, &mut seen))
        .collect();
    let id = text(category, "id");
    let layout = site
        .appearance
        .galleries
        .get(id)
        .and_then(|g| g.layout.as_deref())
        .or_else(|| {
            if site.model["smartLayouts"] == true {
                smart_layout(items(category, "photos"))
            } else {
                None
            }
        })
        .unwrap_or_else(|| text(category, "layout"));
    let tiles = if layout == "film" {
        film(&photos)
    } else {
        book::render(&photos, layout, site.appearance.gallery_spacing)
    };
    let preload = photos.first().map_or_else(|| html! {}, hint);
    (
        preload,
        html! {
            section.gallery data-gallery=(id) aria-label={(site.lang.text(category,"title")) " " (site.lang.gallery)} { (tiles) }
            @if !photos.is_empty() {
                @let labels = &site.lang.viewer;
                div.viewer role="region" aria-label=(labels.name)
                    data-resume-photo=(labels.resume_photo) data-zoom-in=(labels.zoom)
                    data-loading-photo=(labels.loading_photo) data-loading-detail=(labels.loading_detail)
                    data-reset-zoom=(labels.reset_zoom) data-copy=(labels.copy)
                    data-copied=(labels.copied) data-play=(labels.play)
                    data-pause-show=(labels.pause_show) data-fullscreen=(labels.fullscreen)
                    data-exit-fullscreen=(labels.exit_fullscreen) data-show=(labels.show)
                    data-hide=(labels.hide) data-nearby=(labels.nearby)
                    data-saved=(labels.saved) data-show-all=(labels.show_all)
                    data-all=(labels.all) data-back=(labels.back)
                    data-exhibition=(labels.exhibition) data-start=(labels.start)
                    data-pause=(labels.pause) data-resume=(labels.resume)
                    data-exit=(labels.exit) {
                    @for photo in &photos {
                        (photo.shot(site, id, &photos, photo.publish(id, gallery, published).as_deref()))
                    }
                }
                script { (Html::from_already_escaped_const(include_str!("../../assets/viewer.js"))) }
            }
        },
    )
}

fn hint(photo: &Photo) -> Html {
    let sizes = photo.sizes.get().expect("rendered tile");
    let Some(source) = items(photo.data, "sources").first() else {
        return html! { link rel="preload" as="image" href=(&photo.src) fetchpriority="high"; };
    };
    html! {
        @for (i,(_,size)) in sizes.iter().enumerate() {
            link rel="preload" as="image" type=(text(source,"type"))
                media=(media(sizes,i)) imagesrcset=(text(source,"srcset"))
                imagesizes=(size) fetchpriority="high";
        }
    }
}

fn film(photos: &[Photo]) -> Html {
    let desk = match photos.len() {
        0..=4 => 2,
        5..=11 => 3,
        _ => 4,
    };
    let tab = if desk == 2 || photos.iter().any(|p| p.data["feature"] == true) {
        2
    } else {
        3
    };
    // Strip padding and gaps are excluded from the exposed image area.
    let strip = capped(
        vec![
            (0, 87.5),
            (350, 43.),
            (641, 85. / f64::from(tab)),
            (1101, 85. / f64::from(desk)),
        ],
        1600,
    );
    html! {
        div.roll style={"--desk:" (desk) ";--tab:" (tab)} {
            @for run in photos.chunk_by(|a,b| a.data["feature"]!=true && b.data["feature"]!=true) {
                @if run[0].data["feature"]==true {
                    div.print style={"--r:" (run[0].ratio)} { (run[0].tile("",false,capped(vec![(0,94.),(641,69.)],1566))) }
                } @else {
                    div.strip { @for p in run { (p.tile("",true,strip.clone())) } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn render(category: &Value, mark: bool) -> (Html, Html) {
        let model = json!({"markPlaceholders":mark});
        let public_url = crate::config::PublicUrl::default();
        let appearance = crate::appearance::Appearance::default();
        let site = Site::new(&model, 2026, &public_url, &appearance);
        super::render(category, &site, 0, &mut PhotoIndex::new())
    }

    fn frames(widths: &[u32]) -> Vec<Value> {
        widths
            .iter()
            .enumerate()
            .map(|(i, w)| {
                json!({
                    "src":"assets/placeholders/tile-1.svg","w":w,"h":100,"alt":format!("Frame {i}")
                })
            })
            .collect()
    }

    fn markup(layout: &str, photos: &[Value]) -> String {
        render(&json!({"id":"coast","layout":layout,"photos":photos}), true)
            .1
            .into_string()
    }

    #[test]
    fn smart_layout_uses_the_mix_independently_of_order() {
        for (widths, expected) in [
            ([65, 80, 75, 150, 235], "people"),
            ([135, 70, 150, 180, 100], "landscape"),
            ([65, 65, 65, 235, 300], "landscape"),
            ([65, 65, 65, 234, 300], "people"),
            ([65, 80, 100, 125, 150], "featured"),
            ([100; 5], "featured"),
        ] {
            let mut photos = frames(&widths);
            assert_eq!(smart_layout(&photos), Some(expected));
            photos.reverse();
            assert_eq!(smart_layout(&photos), Some(expected));
        }
        assert_eq!(smart_layout(&frames(&[235, 70, 70])), Some("landscape"));
    }

    #[test]
    fn smart_layout_keeps_small_unknown_demo_and_flagged_sets() {
        let photos = frames(&[50; 3]);
        for n in 0..3 {
            assert_eq!(smart_layout(&photos[..n]), None);
        }
        for key in ["w", "h"] {
            let mut missing = photos.clone();
            missing[1][key] = Value::Null;
            assert_eq!(smart_layout(&missing), None);
            missing[1][key] = json!(0);
            assert_eq!(smart_layout(&missing), None);
        }
        for flag in ["placeholder", "full", "isolate", "feature"] {
            let mut flagged = photos.clone();
            flagged[2][flag] = json!(true);
            assert_eq!(smart_layout(&flagged), None);
        }
    }

    fn group_sizes(html: &str, class: &str) -> Vec<usize> {
        html.split(&format!("<div class=\"{class}"))
            .skip(1)
            .map(|group| {
                group
                    .split("</div>")
                    .next()
                    .expect("group")
                    .matches("<figure")
                    .count()
            })
            .collect()
    }

    #[test]
    fn one_ordered_link_and_viewer_per_photo_at_any_count() {
        let photos = frames(&[
            55, 125, 150, 100, 75, 400, 130, 120, 60, 100, 40, 260, 110, 180, 70, 400, 150,
        ]);
        for layout in ["featured", "fauna", "people", "landscape", "urban", "film"] {
            for count in 0..=photos.len() {
                let body = markup(layout, &photos[..count]);
                assert_eq!(body, markup(layout, &photos[..count]));
                assert_eq!(body.matches("<figure").count(), count);
                assert_eq!(body.matches("class=\"shot\"").count(), count);
                assert_eq!(
                    body.matches("class=\"next\"").count(),
                    if count > 1 { count } else { 0 }
                );
                let ids: Vec<_> = body
                    .split("class=\"shot\" id=\"")
                    .skip(1)
                    .map(|shot| shot.split_once('"').expect("id").0)
                    .collect();
                assert_eq!(
                    ids.iter().collect::<std::collections::HashSet<_>>().len(),
                    count
                );
                let mut links = body.split("class=\"frame\" ").skip(1);
                for (i, id) in ids.iter().enumerate() {
                    let n = i + 1;
                    let tile = links.next().expect("tile");
                    assert!(tile.starts_with(&format!("id=\"tile-{n}\" href=\"#{id}\"")));
                    let shot = body.split_once(&format!("id=\"{id}\"")).expect("shot").1;
                    let shot = shot.split("class=\"shot\"").next().expect("group");
                    assert!(shot.contains(&format!("id=\"shot-{n}\" tabindex=\"-1\"")));
                    assert!(shot.contains(&format!("class=\"close\" href=\"#tile-{n}\"")));
                    assert!(shot.contains(&format!("class=\"permalink\" href=\"/coast#{id}\"")));
                    assert!(shot.contains(&format!("href=\"/contact?photo=coast.{id}\"")));
                    assert!(shot.contains(&format!("<span>{n} / {count}</span>")));
                    if count > 1 {
                        let prev = ids[(i + count - 1) % count];
                        let next = ids[n % count];
                        assert!(shot.contains(&format!("class=\"prev\" href=\"#{prev}\"")));
                        assert!(shot.contains(&format!("class=\"next\" href=\"#{next}\"")));
                    }
                }
                assert!(links.next().is_none());
            }
        }
    }

    #[test]
    fn spreads_follow_shape_and_leave_panoramas_whole() {
        let photos = frames(&[67, 150, 178, 75, 78, 560, 64, 69, 72]);
        let featured = markup("featured", &photos);
        assert!(featured.contains("class=\"line stack\""));
        assert_eq!(group_sizes(&featured, "line"), [3, 2, 1, 3]);
        let fauna = markup("fauna", &photos);
        assert_eq!(group_sizes(&fauna, "line"), [2, 3, 1, 3]);
        assert_eq!(
            group_sizes(&markup("custom", &photos), "line"),
            group_sizes(&fauna, "line")
        );
        assert_eq!(
            group_sizes(&markup("people", &photos[..5]), "line"),
            [2, 1, 2]
        );
        assert_eq!(
            group_sizes(&markup("landscape", &photos[3..]), "line"),
            [2, 1, 3]
        );
        assert_eq!(group_sizes(&markup("urban", &photos[..5]), "line"), [3, 2]);
    }

    #[test]
    fn captions_and_emphasis_survive_without_a_stack_or_reordering() {
        let mut photos = frames(&[67, 150, 178, 65, 75]);
        photos[2]["caption"] = json!("A long caption & a <view>");
        let urban = markup("urban", &photos[..3]);
        assert!(!urban.contains("line stack"));
        assert_eq!(
            urban.matches("A long caption &amp; a &lt;view&gt;").count(),
            2
        );
        photos[1]["full"] = json!(true);
        photos[2]["full"] = json!(true);
        let body = markup("featured", &photos);
        assert_eq!(group_sizes(&body, "line"), [1, 1, 1, 2]);
        assert_eq!(group_sizes(&body, "line accent"), [1, 1]);
    }

    #[test]
    fn first_picture_and_preload_share_the_responsive_slot() {
        let mut photos = frames(&[67, 150, 178, 75, 78]);
        photos[0]["src"] = json!("images/featured/first.jpg?v=1");
        photos[0]["sources"] =
            json!([{"type":"image/webp","srcset":"first.webp 800w","detail":"first.webp"}]);
        for layout in [
            "featured",
            "fauna",
            "people",
            "landscape",
            "urban",
            "custom",
        ] {
            let (head, body) = render(&json!({"photos":photos,"layout":layout}), false);
            let head = head.into_string();
            assert_eq!(head.matches("as=\"image\"").count(), 1);
            let sizes = head
                .split_once("imagesizes=\"")
                .expect("slot")
                .1
                .split('"')
                .next()
                .expect("lengths");
            assert!(sizes.contains("svh") && sizes.contains("vw"));
            assert!(
                body.into_string()
                    .contains(&format!("srcset=\"first.webp 800w\" sizes=\"{sizes}\""))
            );
        }
    }

    #[test]
    fn isolates_and_prints_bound_runs_even_when_consecutive() {
        let mut photos = frames(&[150; 12]);
        for i in [3, 4, 10] {
            photos[i]["isolate"] = json!(true);
            photos[i]["feature"] = json!(true);
            photos[i]["caption"] = json!("City & <light>");
        }
        let urban = markup("urban", &photos);
        assert_eq!(urban.matches("class=\"line accent\"").count(), 3);
        let roll = markup("film", &photos);
        assert!(roll.contains("--desk:4;--tab:2"));
        assert_eq!(group_sizes(&roll, "strip"), [3, 5, 1]);
        assert_eq!(group_sizes(&roll, "print"), [1, 1, 1]);
        assert_eq!(
            roll.matches("class=\"num\" aria-hidden=\"true\"").count(),
            9
        );
        assert!(roll.contains("aria-hidden=\"true\">06</span>"));
        for body in [roll, urban] {
            assert_eq!(body.matches("City &amp; &lt;light&gt;").count(), 6);
        }
    }
}
