//! Groups are contiguous slices. Photo numbers, links and viewer order always refer
//! to the original sequence, independent of the layout or viewport.
use maud::{Html, html};
use serde_json::Value;

use super::{items, original, picture, text};
use std::cell::OnceCell;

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

mod masonry;

struct Photo<'a> {
    data: &'a Value,
    n: usize,
    ratio: f64,
    src: String,
    marked: bool,
    sizes: OnceCell<Sizes>,
}

impl<'a> Photo<'a> {
    fn new(data: &'a Value, index: usize, mark: bool) -> Self {
        let ratio = data["w"].as_f64().unwrap_or(1.) / data["h"].as_f64().unwrap_or(1.);
        Self {
            data,
            n: index + 1,
            ratio,
            src: original(data, "src"),
            sizes: OnceCell::new(),
            marked: mark && data["placeholder"] == true,
        }
    }

    fn tile(&self, style: &str, numbered: bool, sizes: Sizes) -> Html {
        self.render_tile(style, numbered, sizes, self.n == 1)
    }

    fn render_tile(&self, style: &str, numbered: bool, sizes: Sizes, hinted: bool) -> Html {
        // WebKit with scripting enabled fetches a preloaded lazy image twice.
        // Only potential preload winners in the single gallery list are eager.
        let loading = if hinted { "eager" } else { "lazy" };
        let attr = sizes_attr(&sizes);
        self.sizes.set(sizes).expect("one tile per photo");
        let alt = text(self.data, "alt");
        let caption = text(self.data, "caption");
        html! {
            figure.ph style={"--r:" (self.ratio) ";" (style)} {
                a.frame id={"tile-" (self.n)} href={"#shot-" (self.n)}
                    aria-label={"View photo " (self.n) @if !alt.is_empty() { ", " (alt) }} {
                    (picture(self.data, &attr, &html! {
                        img loading=(loading) src=(&self.src) alt=(alt) width=(self.data["w"]) height=(self.data["h"]);
                    }))
                    @if self.marked { span.ph__tag { "Placeholder" } }
                }
                @if numbered { span.num aria-hidden="true" { (format!("{:02}", self.n)) } }
                @if !caption.is_empty() { figcaption { (caption) } }
            }
        }
    }

    fn shot(&self, count: usize) -> Html {
        let n = self.n;
        let prev = if n == 1 { count } else { n - 1 };
        let next = if n == count { 1 } else { n + 1 };
        let caption = text(self.data, "caption");
        // Browsers disable native lazy loading when scripting is off.
        // Share the tile request in that case, upgrading via CSS on open.
        let sizes = sizes_attr(self.sizes.get().expect("rendered tile"));
        let viewer = format!("(scripting: enabled) 100vw, {sizes}");
        let sources = items(self.data, "sources");
        let detail = sources.first().map(|first| {
            let url = text(first, "detail");
            if sources.len() == 1 || url == text(&sources[1], "detail") {
                format!("--detail:url(\"{url}\")")
            } else {
                let webp = text(&sources[1], "detail");
                format!("--detail:image-set(url(\"{url}\") type(\"image/avif\"),url(\"{webp}\") type(\"image/webp\"))")
            }
        });
        html! {
            div.shot id={"shot-" (n)} tabindex="-1" role="group" aria-label={"Photo " (n) " of " (count)} {
                a.close href={"#tile-" (n)} aria-label="Close viewer and return to photograph" { "×" }
                (picture(self.data, &viewer, &html! {
                    img loading="lazy" fetchpriority="low" style=[detail] src=(&self.src) alt=(text(self.data,"alt"));
                }))
                div.controls {
                    @if count > 1 {
                        a.prev href={"#shot-" (prev)} aria-label="Previous photograph" { "‹" }
                    }
                    div.legend {
                        span { (n) " / " (count) }
                        @if !caption.is_empty() { p { (caption) } }
                    }
                    @if count > 1 {
                        a.next href={"#shot-" (next)} aria-label="Next photograph" { "›" }
                    }
                }
            }
        }
    }
}

pub(super) fn render(category: &Value, mark: bool) -> (Html, Html) {
    let photos: Vec<_> = items(category, "photos")
        .iter()
        .enumerate()
        .map(|(i, p)| Photo::new(p, i, mark))
        .collect();
    let layout = text(category, "layout");
    let mut winners = Vec::new();
    let tiles = match layout {
        "people" => people(&photos),
        "landscape" => landscape(&photos),
        "urban" => urban(&photos),
        "film" => film(&photos),
        _ => masonry::render(&photos, layout == "featured", &mut winners),
    };
    let preload = if winners.is_empty() {
        photos.first().map_or_else(|| html! {}, |p| hint(p, &[]))
    } else {
        html! {
            @for (i, photo) in photos.iter().enumerate() {
                @if winners.contains(&i) { (hint(photo,&winners)) }
            }
        }
    };
    (
        preload,
        html! {
            section.gallery aria-label={(text(category,"title")) " gallery"} { (tiles) }
            @if !photos.is_empty() {
                div.viewer role="region" aria-label="Photo viewer" {
                    @for photo in &photos { (photo.shot(photos.len())) }
                }
            }
        },
    )
}

fn hint(photo: &Photo, winners: &[usize]) -> Html {
    let sizes = photo.sizes.get().expect("rendered tile");
    let selected = |i: usize| winners.is_empty() || winners[i] == photo.n - 1;
    let Some(source) = items(photo.data, "sources").first() else {
        let query = (!(0..sizes.len()).all(selected)).then(|| {
            (0..sizes.len())
                .filter(|&i| selected(i))
                .map(|i| media(sizes, i))
                .collect::<Vec<_>>()
                .join(", ")
        });
        return html! { link rel="preload" as="image" href=(&photo.src) fetchpriority="high" media=[query]; };
    };
    html! {
        @for (i,(_,size)) in sizes.iter().enumerate() {
            @if selected(i) {
                link rel="preload" as="image" type=(text(source,"type"))
                    media=(media(sizes,i)) imagesrcset=(text(source,"srcset"))
                    imagesizes=(size) fetchpriority="high";
            }
        }
    }
}

// Consume a run from the front, clamping the last group to the remaining frames.
fn groups<'a, 'p>(
    mut photos: &'a [Photo<'p>],
    mut size: impl FnMut(usize, &[Photo]) -> usize,
) -> impl Iterator<Item = &'a [Photo<'p>]> {
    (0..).map_while(move |i| {
        if photos.is_empty() {
            return None;
        }
        let count = size(i, photos).clamp(1, photos.len());
        photos.split_off(..count)
    })
}

fn people(photos: &[Photo]) -> Html {
    let rhythm = if photos.len() <= 4 {
        &[2, 1, 1][..]
    } else {
        &[2, 1, 2, 2, 1][..]
    };
    let sittings = groups(photos, |i, _| rhythm[i % rhythm.len()]);
    html! {
        div.spread {
            @for (i,sitting) in sittings.enumerate() {
                div.sitting {
                    @for (j,p) in sitting.iter().enumerate() {
                        (portrait(p, i%5, sitting.len()==1, j==1))
                    }
                }
            }
        }
    }
}

fn portrait(p: &Photo, beat: usize, solo: bool, second: bool) -> Html {
    let (pair_width, solo_width, phone) = if p.ratio < 0.9 {
        (31, 36, if second { 65 } else { 74 })
    } else if p.ratio > 1.1 {
        (46, 58, 93)
    } else {
        (38, 43, 76)
    };
    let (wide, left, right, down) = if solo {
        (
            solo_width,
            [18, 43, 11, 24, 18][beat].min(100 - solo_width),
            0,
            0,
        )
    } else if second {
        (
            pair_width - 3,
            0,
            [3, 0, 5, 2, 0][beat],
            [14, 0, 7, 18, 0][beat],
        )
    } else {
        (pair_width, [4, 0, 0, 5, 0][beat], 0, 0)
    };
    let side = if p.n.is_multiple_of(2) {
        "end"
    } else {
        "start"
    };
    let style = format!(
        "--wide:{wide}%;--left:{left}%;--right:{right}%;--down:{down}%;--phone:{phone}%;--side:flex-{side}"
    );
    p.tile(
        &style,
        false,
        capped(vec![(0, f64::from(phone)), (641, f64::from(wide))], 1450),
    )
}

fn scene_sizes(scene: &[Photo], j: usize, sum: f64, short: bool) -> Sizes {
    if scene[0].ratio > 2.05 {
        return fixed("100vw");
    }
    let ratio = scene[j].ratio;
    let wide = slot(100. * ratio / sum);
    if scene.len() == 3 {
        let phone = if j == 0 {
            slot(88.)
        } else {
            slot(100. * ratio / (sum - scene[0].ratio))
        };
        vec![(0, phone), (641, wide)]
    } else if short {
        vec![(0, format!("{:.4}vw", 100. * ratio / sum)), (641, wide)]
    } else {
        fixed(&wide)
    }
}

fn landscape(photos: &[Photo]) -> Html {
    let scenes = groups(photos, |_, rest| {
        rest.iter().take(3).take_while(|p| p.ratio < 0.9).count()
    });
    html! {
        div.reel.short[photos.len() <= 4] {
            @for (i,scene) in scenes.enumerate() {
                @let sum = scene.iter().map(|p|p.ratio).sum::<f64>();
                div.scene.pano[scene[0].ratio > 2.05].trio[scene.len()==3] style={"--sum:" (sum)} {
                    @for (j,p) in scene.iter().enumerate() {
                        @let short = i==0 && photos.len()<=4;
                        @let sizes = scene_sizes(scene, j, sum, short);
                        (p.tile("",false,sizes))
                    }
                }
            }
        }
    }
}

// Balance a tall photo against the combined height of the other two.
// Only the first two can span both rows without reversing reading order.
fn cluster(group: &[Photo]) -> Html {
    let right = group[1].ratio < group[0].ratio;
    let tower = group[usize::from(right)].ratio;
    let stack = (group[usize::from(!right)].ratio.recip() + group[2].ratio.recip()).recip();
    let share = (tower / (tower + stack)).clamp(0.31, 0.69);
    let left = if right { 1. - share } else { share };
    html! {
        div.cluster.right[right] style={"--left:" (left) "fr;--right:" (1.-left) "fr"} {
            @for (i,p) in group.iter().enumerate() {
                @let share = if i==0 || (i==2 && right) {left} else {1.-left};
                (p.tile("",false,capped(vec![(0,99.*share)],1850)))
            }
        }
    }
}

fn duo_sizes(beat: usize, wide: f64, phone: f64) -> Sizes {
    let share = wide * [0.988, 0.938, 0.918][beat % 3];
    if beat.is_multiple_of(3) {
        capped(vec![(0, share)], 1850)
    } else {
        capped(vec![(0, phone), (641, share)], 1850)
    }
}

fn duo(group: &[Photo], beat: usize) -> Html {
    let a = &group[0];
    if group.len() == 1 {
        let solo = if a.ratio > 1.1 { 79. } else { 48. };
        return html! { div.single style={"--solo:" (solo) "%"} {
            (a.tile("",false,capped(vec![(0,solo)],1850)))
        } };
    }
    let b = &group[1];
    let bias = if beat.is_multiple_of(2) { 0.06 } else { -0.06 };
    let left = (a.ratio / (a.ratio + b.ratio) + bias).clamp(0.31, 0.69);
    let offset = [8, 2, 12, 4][beat % 4];
    html! {
        div class={"duo beat-" (beat%3)} style={"--offset:" (offset) "%"} {
            (a.tile(&format!("--share:{}",100.*left),false,duo_sizes(beat,100.*left,96.)))
            (b.tile(&format!("--share:{}",100.*(1.-left)),false,duo_sizes(beat,100.*(1.-left),79.)))
        }
    }
}

fn urban(photos: &[Photo]) -> Html {
    // Split at isolates first. An ordinary run of three ends in a cluster,
    // so packing a pair never leaves a false isolate behind.
    let runs = photos.chunk_by(|a, b| a.data["isolate"] != true && b.data["isolate"] != true);
    let blocks = runs.flat_map(|run| {
        groups(run, |i, rest| {
            if rest.len() == 3 || (rest.len() > 5 && i % 3 != 0) {
                3
            } else {
                2
            }
        })
    });
    let mut beats = 0..;
    html! {
        div.sequence {
            @for group in blocks {
                @if group[0].data["isolate"]==true {
                    div.island style={"--r:" (group[0].ratio)} { (group[0].tile("",false,capped(vec![(0,82.),(641,65.)],1662))) }
                } @else {
                    @let beat = beats.next().expect("unbounded");
                    @if group.len()==3 { (cluster(group)) } @else { (duo(group,beat)) }
                }
            }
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
        render(&json!({"layout":layout,"photos":photos}), true)
            .1
            .into_string()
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
                let mut links = body.split("class=\"frame\" ").skip(1);
                for n in 1..=count {
                    assert!(
                        links
                            .next()
                            .expect("tile")
                            .starts_with(&format!("id=\"tile-{n}\" href=\"#shot-{n}\""))
                    );
                    let shot = body
                        .split_once(&format!("id=\"shot-{n}\""))
                        .expect("shot")
                        .1;
                    assert!(
                        shot.split_once('>')
                            .expect("group")
                            .1
                            .starts_with(&format!("<a class=\"close\" href=\"#tile-{n}\""))
                    );
                    assert!(shot.contains(&format!("<span>{n} / {count}</span>")));
                }
                assert!(links.next().is_none());
                if count > 1 {
                    assert!(body.contains(&format!("class=\"prev\" href=\"#shot-{count}\"")));
                    assert!(body.contains("class=\"next\" href=\"#shot-1\""));
                }
            }
        }
    }

    #[test]
    fn flagged_portraits_replace_every_seventh_landscape() {
        let mut photos = frames(&[
            60, 110, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150, 150,
        ]);
        let plain = markup("featured", &photos);
        assert_eq!(group_sizes(&plain, "pack"), [8, 6]);
        assert_eq!(group_sizes(&plain, "full"), [1, 1]);
        photos[0]["full"] = json!(true);
        let explicit = markup("featured", &photos);
        assert_eq!(group_sizes(&explicit, "pack"), [15]);
        assert_eq!(group_sizes(&explicit, "full"), [1]);
        assert_eq!(explicit.matches("--x3:").count(), 15);
        photos[1]["full"] = json!(true);
        assert_eq!(group_sizes(&markup("featured", &photos), "full"), [1, 1]);
        assert_eq!(group_sizes(&markup("fauna", &photos), "pack"), [16]);
    }

    #[test]
    fn pairs_solos_and_triptychs_preserve_sequence() {
        let photos = frames(&[150, 150, 70, 80, 75, 90, 206, 60, 60]);
        let short = markup("people", &photos[..4]);
        assert_eq!(group_sizes(&short, "sitting"), [2, 1, 1]);
        assert!(short.contains("--wide:46%") && short.contains("--wide:43%"));
        assert_eq!(
            group_sizes(&markup("people", &photos), "sitting"),
            [2, 1, 2, 2, 1, 1]
        );
        let scenes = markup("landscape", &photos);
        assert_eq!(group_sizes(&scenes, "scene"), [1, 1, 3, 1, 1, 2]);
        assert!(scenes.contains("scene trio") && scenes.contains("scene pano"));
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
        assert_eq!(group_sizes(&urban, "island"), [1, 1, 1]);
        assert_eq!(group_sizes(&urban, "cluster"), [3, 3]);
        assert_eq!(group_sizes(&urban, "duo"), [2]);
        assert_eq!(group_sizes(&urban, "single"), [1]);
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
