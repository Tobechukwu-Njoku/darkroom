//! All distances are percentages of the wall width. CSS picks one geometry
//! per breakpoint without moving or duplicating any photo link.
use super::{Photo, hint};
use maud::{Html, html};
use std::fmt::Write;

#[derive(Debug)]
struct Tile {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

struct Wall {
    tiles: Vec<Tile>,
    height: f64,
    score: f64,
}

fn pack(photos: &[Photo], weights: &[f64], gap: f64, bridge: bool) -> Wall {
    let gaps: f64 = weights[1..].iter().map(|_| gap).sum();
    let available = (100. - gaps) / weights.iter().sum::<f64>();
    let mut bottom = vec![0_f64; weights.len()];
    let mut tiles = Vec::with_capacity(photos.len());
    let mut order = (0..weights.len()).collect::<Vec<_>>();
    for photo in photos {
        order.sort_unstable_by(|&a, &b| bottom[a].total_cmp(&bottom[b]).then(a.cmp(&b)));
        let first = order[0];
        let mut left = first;
        let mut right = first;
        let mut width = weights[first] * available;
        // Only bridge the two shortest tracks. Taking a taller neighbour
        // instead could place the next link above this one.
        if bridge && photo.ratio >= 2.4 && order.len() > 1 {
            let second = order[1];
            if first.abs_diff(second) == 1 && bottom[second] - bottom[first] < 0.3 * width {
                left = first.min(second);
                right = first.max(second);
                width += gap + weights[second] * available;
            }
        }
        let x = weights[..left].iter().map(|w| w * available + gap).sum();
        let y = bottom[left].max(bottom[right]);
        let height = width / photo.ratio;
        bottom[left..=right].fill(y + height + gap);
        tiles.push(Tile {
            x,
            y,
            width,
            height,
        });
    }
    let high = bottom.iter().copied().fold(0., f64::max);
    let low = bottom.iter().copied().fold(high, f64::min);
    Wall {
        tiles,
        height: high - gap,
        score: high + 0.25 * (high - low),
    }
}

fn featured(photos: &[Photo], tracks: usize, gap: f64) -> Wall {
    let limit = match photos.len() {
        1 => 1,
        2..=4 => 2,
        5 => 3,
        _ => 4,
    };
    let patterns: &[&[f64]] = match tracks.min(limit) {
        1 => &[&[1.]],
        2 => &[&[0.58, 0.42], &[0.42, 0.58], &[0.57, 0.43], &[0.43, 0.57]],
        3 => &[
            &[1.24, 0.98, 0.78],
            &[0.78, 0.98, 1.24],
            &[1.15, 0.78, 1.07],
            &[0.81, 0.98, 1.21],
        ],
        _ => &[
            &[0.86, 1.21, 0.8, 1.13],
            &[1.13, 0.8, 1.21, 0.86],
            &[1.2, 0.9, 1.1, 0.8],
            &[0.8, 1.1, 0.9, 1.2],
        ],
    };
    patterns
        .iter()
        .map(|w| pack(photos, w, gap, false))
        .min_by(|a, b| a.score.total_cmp(&b.score))
        .expect("nonempty patterns")
}

fn fauna(photos: &[Photo], tracks: usize, gap: f64) -> Wall {
    match photos.len() {
        1 => pack(photos, &[1.], gap, false),
        2..=4 => (71..=129)
            .map(|i| {
                let share = f64::from(i) / 200.;
                pack(photos, &[share, 1. - share], gap, false)
            })
            .min_by(|a, b| a.score.total_cmp(&b.score))
            .expect("nonempty splits"),
        _ => pack(photos, &[1.; 5][..tracks], gap, true),
    }
}

fn wall(photos: &[Photo], weighted: bool, preload: &mut Html) -> Html {
    // Representative visible depths below the introduction in wall-width units.
    let breakpoints = if weighted {
        [
            (0, 2, 2.6, 160.),
            (480, 2, 2., 100.),
            (1000, 3, 1.5, 41.),
            (1500, 4, 1.22, 39.),
        ]
    } else {
        [
            (0, 2, 1.6, 160.),
            (700, 3, 1.05, 100.),
            (1100, 4, 0.74, 41.),
            (1500, 5, 0.62, 39.),
        ]
    };
    let mut heights = String::new();
    let mut styles = vec![String::new(); photos.len()];
    let mut winners = Vec::new();
    for (i, (min, tracks, gap, depth)) in breakpoints.into_iter().enumerate() {
        let packed = if weighted {
            featured(photos, tracks, gap)
        } else {
            fauna(photos, tracks, gap)
        };
        write!(heights, "--h{i}:{:.6}cqw;", packed.height).expect("string");
        for (style, t) in styles.iter_mut().zip(&packed.tiles) {
            write!(
                style,
                "--x{i}:{:.6}%;--y{i}:{:.6}cqw;--w{i}:{:.6}%;",
                t.x, t.y, t.width
            )
            .expect("string");
        }
        if photos[0].n == 1 {
            let area = |t: &Tile| t.width * t.height.min(depth - t.y).max(0.);
            let winner = (0..photos.len())
                .rev()
                .max_by(|&a, &b| area(&packed.tiles[a]).total_cmp(&area(&packed.tiles[b])))
                .expect("nonempty run");
            if winners.last().is_none_or(|&(_, last)| last != winner) {
                winners.push((min, winner));
            }
        }
    }
    if winners.len() > 1 {
        *preload = html! {
            @for (i,&(min,winner)) in winners.iter().enumerate() {
                @let media = match winners.get(i+1) {
                    Some((max,_)) => format!("({min}px <= width < {max}px)"),
                    None => format!("(min-width: {min}px)"),
                };
                (hint(&photos[winner],Some(&media)))
            }
        };
    } else if let Some(&(_, winner)) = winners.first() {
        *preload = hint(&photos[winner], None);
    }
    html! {
        div.wall.compact[!weighted && photos.len()<=4] {
            div.pack style=(heights) {
                @for (photo,style) in photos.iter().zip(styles) { (photo.tile(&style,false)) }
            }
        }
    }
}

pub(super) fn render(photos: &[Photo], weighted: bool, preload: &mut Html) -> Html {
    let explicit = photos.iter().any(|p| p.data["full"] == true);
    let mut landscapes = 0_usize;
    let full: Vec<_> = photos
        .iter()
        .map(|p| {
            if explicit {
                return p.data["full"] == true;
            }
            if p.ratio <= 1.1 {
                return false;
            }
            landscapes += 1;
            landscapes.is_multiple_of(7)
        })
        .collect();
    let is_break = |p: &Photo| weighted && full[p.n - 1];
    html! {
        div.masonry.featured[weighted].fauna[!weighted] {
            @for run in photos.chunk_by(|a,b| !is_break(a) && !is_break(b)) {
                @if is_break(&run[0]) {
                    div.full { (run[0].tile("",false)) }
                } @else {
                    (wall(run,weighted,preload))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn packed_geometry_is_ordered_and_disjoint() {
        let data = json!({"w":1,"h":1});
        let photos: Vec<_> = (0..40)
            .map(|i| {
                let mut photo = Photo::new(&data, i, false);
                photo.ratio = [0.6, 1., 1.5, 3.6, 0.74, 2.4, 0.4][i % 7];
                photo
            })
            .collect();
        for count in 1..=photos.len() {
            for n in 2..=5 {
                for wall in [
                    featured(&photos[..count], n, 1.5),
                    fauna(&photos[..count], n, 0.74),
                ] {
                    assert_eq!(wall.tiles.len(), count);
                    for (i, t) in wall.tiles.iter().enumerate() {
                        assert!(t.x >= 0. && t.x + t.width <= 100.000_001);
                        assert!(t.y >= 0. && t.y + t.height <= wall.height + 0.000_001);
                        for p in &wall.tiles[..i] {
                            assert!(p.y <= t.y);
                            assert!(
                                p.x + p.width <= t.x
                                    || t.x + t.width <= p.x
                                    || p.y + p.height <= t.y
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn equal_height_neighbours_can_share_a_panorama() {
        let data = json!({"w":1,"h":1});
        let mut photos: Vec<_> = (0..5).map(|i| Photo::new(&data, i, false)).collect();
        photos[2].ratio = 2.4;
        assert!(fauna(&photos, 2, 1.).tiles[2].width > 99.);
        photos[0].ratio = 0.5;
        assert!(fauna(&photos, 2, 1.).tiles[2].width < 50.);
    }

    #[test]
    fn short_fauna_balances_one_large_portrait_against_three_neighbours() {
        let data = json!({"w":1,"h":1});
        let mut photos: Vec<_> = (0..4).map(|i| Photo::new(&data, i, false)).collect();
        for (photo, ratio) in photos.iter_mut().zip([0.7345, 1.5, 1.6, 0.8968]) {
            photo.ratio = ratio;
        }
        let wall = fauna(&photos, 5, 0.74);
        assert!((63. ..65.).contains(&wall.tiles[0].width));
        let last = &wall.tiles[3];
        assert!((wall.tiles[0].height - last.y - last.height).abs() < 2.);
    }
}
