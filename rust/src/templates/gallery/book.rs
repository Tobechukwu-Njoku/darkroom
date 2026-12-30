//! Plan contiguous spreads. Each photograph has one link, including when the
//! same spread becomes a vertical sequence on a phone.
use super::{Photo, fixed, text};
use maud::{Html, html};

#[derive(Clone, Copy, PartialEq)]
enum Book {
    Featured,
    Fauna,
    People,
    Landscape,
    Urban,
}

impl Book {
    fn accent(self, p: &Photo) -> bool {
        match self {
            Self::Featured => p.data["full"] == true,
            Self::Urban => p.data["isolate"] == true,
            _ => false,
        }
    }

    // Target the sum of the aspect ratios, i.e. row width / image height.
    // An extreme panorama or a marked photo can always stand alone.
    fn cost(self, row: &[Photo]) -> Option<f64> {
        let first = &row[0];
        if row.iter().any(|p| self.accent(p) || p.ratio >= 2.65)
            || (self == Self::Featured && first.n == 1)
        {
            return (row.len() == 1).then_some(0.);
        }
        let sum = row.iter().map(|p| p.ratio).sum::<f64>();
        if row.iter().any(|p| p.ratio < 0.18 * sum) {
            return None;
        }
        let target = match self {
            Self::Featured => 2.6,
            Self::Fauna => 3.55,
            Self::People => {
                if row.len() > 2 || row.iter().any(|p| p.ratio < 0.26 * sum) {
                    return None;
                }
                1.9
            }
            Self::Landscape => {
                if row.len() > 1 && row.iter().any(|p| p.ratio >= 1.1) {
                    return None;
                }
                1.6
            }
            Self::Urban => {
                if row.len() > 2 {
                    return None;
                }
                2.2
            }
        };
        Some((sum - target).powi(2))
    }
}

#[derive(Clone, Copy)]
enum Spread {
    Row(usize),
    Stack,
}

impl Spread {
    fn count(self) -> usize {
        match self {
            Self::Row(n) => n,
            Self::Stack => 3,
        }
    }
}

fn stack_ratio(row: &[Photo]) -> f64 {
    (row[1].ratio.recip() + row[2].ratio.recip()).recip()
}

// Work backwards so a pair can give way to a better ending. At most five
// candidates at each position, independent of the length of the gallery.
fn plan(photos: &[Photo], book: Book) -> Vec<Spread> {
    let mut costs = vec![0.; photos.len() + 1];
    let mut choices = vec![Spread::Row(1); photos.len()];
    for i in (0..photos.len()).rev() {
        let rest = &photos[i..];
        costs[i] = f64::INFINITY;
        for n in 1..=rest.len().min(4) {
            if let Some(cost) = book.cost(&rest[..n]) {
                let total = cost + costs[i + n];
                if total < costs[i] {
                    costs[i] = total;
                    choices[i] = Spread::Row(n);
                }
            }
        }
        let lead = book == Book::Featured && i == 0;
        if (lead || book == Book::Urban) && rest.len() >= 3 {
            let trio = &rest[..3];
            let left = trio[0].ratio;
            let right = stack_ratio(trio);
            let share = left / (left + right);
            let suitable = (0.37..=0.68).contains(&share)
                && trio.iter().all(|p| {
                    !book.accent(p) && p.ratio < 2.65 && text(p.content, "caption").is_empty()
                })
                && trio[1..].iter().all(|p| right / p.ratio >= 0.29);
            let cost = (left + right - 1.75).powi(2) + costs[i + 3];
            if suitable && (lead || cost < costs[i]) {
                costs[i] = cost;
                choices[i] = Spread::Stack;
            }
        }
    }
    choices
}

// A line has width sum * height + extra. Each column takes a share of
// (width - extra), less the internal gap of a two-photo stack.
struct Line {
    sum: f64,
    extra: f64,
    limit: f64,
}

impl Line {
    fn new(book: Book, row: &[Photo], stack: bool, gap: f64) -> Self {
        let (sum, extra) = if stack {
            // The shorter column loses one vertical gap. Its width is
            // (height - gap) * right, with another gap between columns.
            let right = stack_ratio(row);
            (row[0].ratio + right, gap * (1. - right))
        } else {
            (
                row.iter().map(|p| p.ratio).sum(),
                row[1..].iter().map(|_| gap).sum(),
            )
        };
        // Keep adjacent lines on a common edge, even on wide displays.
        // Narrow spreads pull in further so a portrait fits in the viewport.
        let (edge, height): (f64, f64) = match book {
            Book::Landscape => (132., 86.),
            Book::Fauna => (160., 82.),
            Book::People => (116., 82.),
            Book::Featured | Book::Urban => (120., 82.),
        };
        Self {
            sum,
            extra,
            limit: edge.min(height * sum),
        }
    }

    // Mirror .book and its phone breakpoint. WebKit requires simple lengths
    // in sizes, so express the height and page caps as media conditions.
    fn sizes(&self, photo: &Photo, share: f64, subtract: f64) -> String {
        let phone = 82. * photo.ratio;
        let phone_limit = phone / 0.94;
        let cap = 1560. * share - subtract;
        let cap_height = 156_000. / self.limit;
        let limit = self.limit / 0.94;
        let vertical = self.limit * share;
        let horizontal = 94. * share;
        format!(
            "(width < 534px) and (min-width: calc({phone:.4}svh + 32px)) {phone:.4}svh, \
             (width < 534px) calc(100vw - 32px), \
             (width < 700px) and (min-width: {phone_limit:.4}svh) {phone:.4}svh, (width < 700px) 94vw, \
             (min-width: 1660px) and (min-height: {cap_height:.3}px) {cap:.3}px, \
             (min-width: {limit:.4}svh) calc({vertical:.4}svh - {subtract:.4}px), \
             calc({horizontal:.4}vw - {subtract:.4}px)"
        )
    }
}

fn spread(book: Book, row: &[Photo], stack: bool, gap: f64) -> Html {
    let accent = book.accent(&row[0]);
    let line = Line::new(book, row, stack, gap);
    let left = stack.then(|| {
        let share = row[0].ratio / line.sum;
        format!(
            ";--left:calc({:.6}% - {:.6}px)",
            100. * share,
            line.extra * share
        )
    });
    html! {
        div.line.stack[stack].accent[accent] style={"--limit:" (line.limit) "svh" (left.unwrap_or_default())} {
            @for (i,p) in row.iter().enumerate() {
                @let (ratio,inset) = if stack && i>0 {
                    let right = stack_ratio(row);
                    (right, right*gap)
                } else { (p.ratio,0.) };
                @let share = ratio / line.sum;
                @let subtract = line.extra * share + inset;
                @let style = if stack { String::new() } else {
                    format!("--column:calc({:.6}% - {subtract:.6}px)",100.*share)
                };
                (p.tile(&style, false, fixed(&line.sizes(p,share,subtract))))
            }
        }
    }
}

pub(super) fn render(photos: &[Photo], layout: &str, spacing: Option<u8>) -> Html {
    let (book, gap) = match layout {
        "featured" => (Book::Featured, 12.),
        "people" => (Book::People, 18.),
        "landscape" => (Book::Landscape, 12.),
        "urban" => (Book::Urban, 12.),
        _ => (Book::Fauna, 8.),
    };
    let gap = spacing.map_or(gap, f64::from);
    let plan = plan(photos, book);
    let mut start = 0;
    let lines = std::iter::from_fn(|| {
        let choice = *plan.get(start)?;
        let row = &photos[start..start + choice.count()];
        start += row.len();
        Some(spread(book, row, matches!(choice, Spread::Stack), gap))
    });
    html! {
        div.book.featured[book==Book::Featured].people[book==Book::People].landscape[book==Book::Landscape].urban[book==Book::Urban] style={"--gap:" (gap) "px"} {
            @for line in lines { (line) }
        }
    }
}
