//! A single queue per watcher. Rayon only sees work for the available
//! slots, so a live drop can overtake even a large cold-start backlog.
use std::{
    collections::VecDeque,
    io::{self, Cursor, Read},
    sync::Arc,
};

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage, metadata::Orientation};
use rgb::FromSlice;
use tokio::sync::mpsc;

use super::{
    Library,
    colour::{self, MAX_PROFILE},
    files::{self, Stamp},
    manifest::{self, DETAIL, LADDER, Photo},
};

#[derive(Debug, PartialEq, Eq, Clone)]
struct Job {
    path: String,
    source: Stamp,
    w: u32,
    format: &'static str,
}

impl Job {
    fn missing(&self, library: &Library) -> bool {
        if self.format == "jxl" && !library.jxl_output {
            return false;
        }
        library.photos.get(&self.path).is_some_and(|p| {
            p.source == self.source
                && (!p.download_slot(&self.path, self.w, self.format)
                    || library.downloads.web.contains(&self.path))
                && !p
                    .variants
                    .iter()
                    .chain(&p.download)
                    .any(|v| v.w == self.w && v.format == self.format)
        })
    }

    fn run(&self, library: &Library) -> io::Result<()> {
        let file = files::source(&library.root, &self.path)?;
        if Stamp::read(&file)? != self.source {
            return Ok(());
        }
        let mut bytes = vec![0; usize::try_from(self.source.size).expect("bounded source")];
        (&file).read_exact(&mut bytes)?;
        if Stamp::read(&file)? != self.source {
            return Ok(());
        }
        let photo = &library.photos[&self.path];
        let mut pixels = if super::jxl::matches(&self.path) {
            let layout = (photo.width, photo.height, photo.orientation);
            let source = super::jxl::decode(&bytes, Some(layout), 512 * 1024 * 1024)?;
            let (width, height) = photo.fit(self.w);
            resample(&source, width, height)?
        } else if let Some(codec) = super::heif::Codec::for_path(&self.path) {
            let source = super::heif::decode(
                codec,
                &bytes,
                (photo.width, photo.height, photo.orientation),
                MAX_PIXELS,
                512 * 1024 * 1024,
            )?;
            let (width, height) = photo.fit(self.w);
            resample(&source, width, height)?
        } else {
            resize(&bytes, photo, self.w)?
        };
        if let crate::appearance::Copies::Marked(mark) = &library.copies {
            mark.apply(&mut pixels)?;
        }
        let mut output = encode(&pixels, self.format)?;
        // A small photo already encoded with our settings can round-trip
        // byte for byte. Try a different quality before failing closed.
        let distinct = library.copies.id().is_some()
            || (self.format == "webp" && library.downloads.web.contains(&self.path));
        if distinct
            && output == bytes
            && !matches!(library.copies, crate::appearance::Copies::Marked(_))
        {
            output = match self.format {
                "webp" => encode_webp(&pixels, 75.)?,
                "avif" => encode_avif(&pixels, 75.)?,
                _ => output,
            };
        }
        if distinct && output == bytes {
            return Err(io::Error::other("display copy matches original bytes"));
        }
        manifest::publish(library, &self.path, self.w, self.format, &output)
    }
}

pub(crate) struct Pipeline {
    library: Arc<Library>,
    reported: Option<CacheUsage>,
    progress: Progress,
    last_progress: Option<(Progress, bool)>,
    waiting: bool,
    pending: VecDeque<Job>,
    running: Vec<Job>,
    limit: usize,
    send: mpsc::UnboundedSender<Job>,
    done: mpsc::UnboundedReceiver<Job>,
}

#[derive(Default, Clone, Copy)]
struct Copies {
    required: usize,
    ready: usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Progress {
    discovered: usize,
    processed: usize,
    skipped: usize,
    variants_ready: usize,
    variants_required: usize,
}

impl Progress {
    fn count(discovered: usize, copies: &[Copies]) -> Self {
        let mut counts = Self {
            discovered,
            skipped: discovered - copies.len(),
            ..Self::default()
        };
        for photo in copies {
            counts.variants_required += photo.required;
            counts.variants_ready += photo.ready;
            if photo.required == 0 {
                counts.skipped += 1;
            } else if photo.ready == photo.required {
                counts.processed += 1;
            }
        }
        counts
    }

    fn remaining(self) -> usize {
        self.discovered - self.skipped - self.processed
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct CacheUsage {
    files: u64,
    bytes: u64,
}

impl CacheUsage {
    fn verified(library: &Library) -> Self {
        let mut usage = Self::default();
        for variant in library
            .photos
            .values()
            .flat_map(|p| p.variants.iter().chain(&p.download))
        {
            if let Some(stamp) = variant.stamp {
                usage.files += 1;
                usage.bytes = usage.bytes.saturating_add(stamp.size);
            }
        }
        usage
    }
}

impl Pipeline {
    pub(crate) fn new(limit: usize) -> Self {
        let (send, done) = mpsc::unbounded_channel();
        Self {
            library: Arc::default(),
            reported: None,
            progress: Progress::default(),
            last_progress: None,
            waiting: false,
            pending: VecDeque::new(),
            running: vec![],
            limit,
            send,
            done,
        }
    }

    // On ordinary notifications, only add newly missing slots. In particular,
    // don't requeue a completed job while its manifest change is in flight.
    // The periodic full scan retries transient failures, including lost mounts.
    pub(crate) fn reconcile(&mut self, library: Arc<Library>, retry: bool) {
        // Don't mark a new source as queued until the index can accept
        // output. A busy producer or missing mount will trigger a rescan.
        if !library.cache_ready() {
            if !self.waiting && self.pending.is_empty() && self.running.is_empty() {
                tracing::info!(
                    discovered = library.discovered,
                    "waiting for photo folders or cache before processing"
                );
                self.waiting = true;
                self.last_progress = None;
            }
            return;
        }
        self.waiting = false;
        if !retry && Arc::ptr_eq(&self.library, &library) {
            self.report_usage();
            return;
        }
        if retry {
            self.pending.clear();
        } else {
            self.pending.retain(|job| job.missing(&library));
        }
        let mut jobs = VecDeque::new();
        // Count each eligible slot once, independently of queue order and retries.
        // Reconciled photos contain only verified variants. Even a successful
        // worker return can mean the source changed and nothing was published.
        let mut copies = vec![Copies::default(); library.photos.len()];
        for format in ["webp", "avif"]
            .into_iter()
            .chain(library.jxl_output.then_some("jxl"))
        {
            let zoom = (format == "webp").then_some(DETAIL);
            for w in LADDER.into_iter().chain(zoom) {
                for ((path, photo), count) in library.photos.iter().zip(&mut copies) {
                    if w == DETAIL && !library.needs_display_copy(path) {
                        continue;
                    }
                    let selected = library.downloads.web.contains(path);
                    if !eligible(path, photo, w, format, selected) {
                        continue;
                    }
                    let job = Job {
                        path: path.clone(),
                        source: photo.source,
                        w,
                        format,
                    };
                    count.required += 1;
                    let missing = job.missing(&library);
                    count.ready += usize::from(!missing);
                    if missing
                        && (retry || !job.missing(&self.library))
                        && !self.running.contains(&job)
                    {
                        jobs.push_back(job);
                    }
                }
            }
        }
        jobs.append(&mut self.pending);
        self.pending = jobs;
        self.progress = Progress::count(library.discovered, &copies);
        self.library = library;
        self.report_usage();
    }

    fn report_progress(&mut self, idle: bool) {
        let now = self.progress;
        if let Some((last, was_idle)) = self.last_progress {
            // A retry with no change should not repeat the same warning.
            if last == now && (was_idle || !idle || now.remaining() == 0) {
                if idle {
                    self.last_progress = Some((now, true));
                }
                return;
            }
            // Coalesce updates during a batch, including new arrivals.
            let step = (now.variants_required / 10).max(25);
            if !idle
                && !was_idle
                && now.variants_ready.abs_diff(last.variants_ready) < step
                && now.variants_required.abs_diff(last.variants_required) < step
            {
                return;
            }
        }
        tracing::info!(
            discovered = now.discovered,
            processed = now.processed,
            skipped = now.skipped,
            remaining = now.remaining(),
            variants_ready = now.variants_ready,
            variants_required = now.variants_required,
            "photo processing"
        );
        if idle && now.remaining() != 0 {
            tracing::warn!(
                "some photo copies are missing. Check the originals and cache write access. Darkroom will retry automatically"
            );
        }
        self.last_progress = Some((now, idle));
    }

    // One initial snapshot, then changed totals only when the queue drains.
    fn report_usage(&mut self) {
        let idle = self.pending.is_empty() && self.running.is_empty();
        self.report_progress(idle);
        if self.reported.is_some() && !idle {
            return;
        }
        let usage = CacheUsage::verified(&self.library);
        if self.reported != Some(usage) {
            tracing::info!(
                files = usage.files,
                bytes = usage.bytes,
                "verified photo cache usage"
            );
            self.reported = Some(usage);
        }
    }

    pub(crate) fn dispatch(&mut self) {
        while self.running.len() < self.limit {
            let Some(job) = self.pending.pop_front() else {
                break;
            };
            self.running.push(job.clone());
            let library = self.library.clone();
            let done = self.send.clone();
            rayon::spawn_fifo(move || {
                // A decoder panic must not abort the server or strand a slot.
                // Report missing copies together after reconciliation. Decoder
                // errors may contain private data and repeat for every size.
                if std::panic::catch_unwind(|| job.run(&library)).is_err() {
                    tracing::warn!("photo encoder panicked");
                }
                let _ = done.send(job);
            });
        }
    }

    pub(crate) async fn completed(&mut self) {
        let job = self.done.recv().await.expect("pipeline owns sender");
        self.running.retain(|running| *running != job);
    }
}

const MAX_PIXELS: u64 = 100_000_000;

// Bound the snapshot, decoded pixels and working buffers per worker.
// Marked, protected and compatibility images need copies even at full size.
fn eligible(path: &str, photo: &Photo, w: u32, format: &str, selected: bool) -> bool {
    if photo.width == 0 {
        return false;
    }
    let size = photo.fit(w);
    // JPEG XL requires both sides to be at least two pixels. Encode the
    // final original-sized candidate too, but only for photos with a ladder.
    let full = (photo.width, photo.height);
    let needed = if format == "jxl" {
        size.0.min(size.1) >= 2 && (photo.requires_copy(path) || photo.fit(LADDER[0]) != full)
    } else {
        photo.requires_copy(path)
            || size != full
            || (selected && photo.download_slot(path, w, format))
    };
    needed
        && photo.source.size <= 128 * 1024 * 1024
        && u64::from(photo.width) * u64::from(photo.height) <= MAX_PIXELS
        && photo.first_width(w) == w
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            ["jpg", "jpeg", "png", "webp", "avif", "heic", "heif", "jxl"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

fn resize(bytes: &[u8], photo: &Photo, w: u32) -> io::Result<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    let raw = if photo.orientation >= 5 {
        (photo.height, photo.width)
    } else {
        (photo.width, photo.height)
    };
    limits.max_image_width = Some(raw.0);
    limits.max_image_height = Some(raw.1);
    // Bound ancillary data, including compressed PNG profiles. The output
    // buffer is accounted for separately, as in ImageReader::decode.
    let mut header_limits = limits.clone();
    header_limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(header_limits);
    let webp = reader.format() == Some(image::ImageFormat::WebP);
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    if decoder.dimensions() != raw {
        return Err(io::ErrorKind::InvalidData.into());
    }
    limits
        .reserve(decoder.total_bytes())
        .map_err(io::Error::other)?;
    decoder.set_limits(limits).map_err(io::Error::other)?;
    let icc = if webp {
        // image 0.25 does not forward Limits to image-webp's metadata
        // reader. Bound the declared ICCP length before it allocates.
        let mut metadata =
            image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(io::Error::other)?;
        metadata.set_memory_limit(MAX_PROFILE);
        metadata.icc_profile().map_err(|error| match error {
            image_webp::DecodingError::MemoryLimitExceeded => io::ErrorKind::FileTooLarge.into(),
            other => io::Error::other(other),
        })?
    } else {
        decoder.icc_profile().map_err(io::Error::other)?
    };
    let profile = colour::profile(icc.as_deref(), photo.colour)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    let orientation =
        Orientation::from_exif(photo.orientation).ok_or(io::ErrorKind::InvalidData)?;
    // Quarter turns allocate a second plane. Rotate whichever is smaller.
    let source = if image.color().bytes_per_pixel() > 4 {
        let mut display = DynamicImage::ImageRgba8(colour::to_srgb(image, profile.as_ref())?);
        display.apply_orientation(orientation);
        display.into_rgba8()
    } else {
        image.apply_orientation(orientation);
        colour::to_srgb(image, profile.as_ref())?
    };
    let (width, height) = photo.fit(w);
    resample(&source, width, height)
}

pub(super) fn resample(source: &RgbaImage, width: u32, height: u32) -> io::Result<RgbaImage> {
    let mut output = RgbaImage::new(width, height);
    // FIR's alpha path multiplies before filtering and divides afterwards.
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3))
        .use_alpha(true);
    Resizer::new()
        .resize(source, &mut output, &options)
        .map_err(io::Error::other)?;
    Ok(output)
}

// Pass only the oriented pixel plane. No container metadata is copied.
fn encode_webp(image: &RgbaImage, quality: f32) -> io::Result<Vec<u8>> {
    webpx::EncoderConfig::new()
        .quality(quality)
        .thread_level(0)
        .encode_rgba(image, image.width(), image.height(), webpx::Unstoppable)
        .map_err(io::Error::other)
}

fn encode(image: &RgbaImage, format: &str) -> io::Result<Vec<u8>> {
    match format {
        "webp" => encode_webp(image, 80.),
        "avif" => encode_avif(image, 80.),
        "jxl" => encode_jxl(image),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn encode_jxl(image: &RgbaImage) -> io::Result<Vec<u8>> {
    use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
    let (w, h) = image.dimensions();
    let options = EncoderOptions::new(w as usize, h as usize, ColorSpace::RGBA, BitDepth::Eight)
        .set_num_threads(0);
    let mut bytes = Vec::new();
    zune_jpegxl::JxlSimpleEncoder::new(image, options)
        .encode(&mut bytes)
        .map_err(|_| io::Error::other("JPEG XL encoding failed"))?;
    Ok(bytes)
}

fn encode_avif(image: &RgbaImage, quality: f32) -> io::Result<Vec<u8>> {
    let (w, h) = image.dimensions();
    ravif::Encoder::new()
        .with_num_threads(Some(1))
        .with_quality(quality)
        .encode_rgba(ravif::Img::new(
            image.as_raw().as_rgba(),
            w as usize,
            h as usize,
        ))
        .map(|encoded| encoded.avif_file)
        .map_err(io::Error::other)
}

#[cfg(test)]
mod avif_tests;

#[cfg(test)]
mod colour_tests;

#[cfg(test)]
mod heic_tests;

#[cfg(test)]
mod jxl_output_tests;

#[cfg(test)]
mod jxl_tests;

#[cfg(test)]
mod progress_tests;

#[cfg(test)]
mod watermark_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsenv::Env;
    use image::{ImageFormat, Rgba};
    use moxcms::ColorProfile;
    use std::fs;

    pub(super) fn png(image: &RgbaImage) -> Vec<u8> {
        let mut data = Cursor::new(Vec::new());
        image
            .write_to(&mut data, ImageFormat::Png)
            .expect("fixture");
        data.into_inner()
    }

    #[tokio::test]
    async fn automatic_theme_tracks_verified_cover_across_refresh_and_restart() -> io::Result<()> {
        use crate::{AppState, photos::webp::CHECKS, router_with, startup_at};
        use axum::{Router, body::Body, http::Request};
        use tower::ServiceExt;

        async fn page(app: &Router, path: &str, bg: &str) -> String {
            let req = Request::builder()
                .uri(path)
                .body(Body::empty())
                .expect("request");
            let response = app.clone().oneshot(req).await.expect("router");
            let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
                .await
                .expect("page");
            let html = String::from_utf8(bytes.to_vec()).expect("HTML");
            assert!(
                html.contains(&format!("name=\"theme-color\" content=\"{bg}\"")),
                "{path}"
            );
            assert!(html.contains(&format!(":root {{ --bg: {bg}; --accent:")));
            html
        }

        let root = tempfile::tempdir()?;
        let mut env = Env::empty();
        env.set("THEME", "auto")
            .set("PUBLIC_URL", "https://photos.example")
            .set("GALLERIES", "featured,film");
        let (cfg, content) = startup_at(&env, root.path()).expect("config");
        let dir = cfg.photos_dir.join("featured");
        fs::create_dir_all(&dir)?;
        let cover = dir.join("2.png");
        let solid = |rgba| png(&RgbaImage::from_pixel(600, 400, Rgba(rgba)));
        fs::write(
            dir.join("1.png"),
            png(&RgbaImage::from_pixel(500, 600, Rgba([0, 255, 0, 255]))),
        )?;
        fs::write(&cover, solid([220, 20, 20, 255]))?;
        let state = AppState::new(&cfg, content.clone(), 2026)?;
        let app = router_with(state.clone());
        let refresh = || state.refresh(&cfg, content.clone(), 2026);
        let generate = |path: &str| -> io::Result<()> {
            let library = Library::scan(&cfg, None, None)?;
            Job {
                path: path.into(),
                source: library.photos[path].source,
                w: 400,
                format: "webp",
            }
            .run(&library)
        };
        generate("featured/1.png")?;
        refresh()?;
        page(&app, "/", "#060608").await;
        generate("featured/2.png")?;
        CHECKS.set(0);
        refresh()?;
        let red = page(&app, "/", "#180808").await;
        assert!(red.contains(".viewer { --bg: #060608; }"));
        let (_, link) = red.split_once(r#"class="permalink" href=""#).expect("link");
        let (portrait, _) = link.split_once('#').expect("fragment");
        assert!(portrait.starts_with("/photo/"));
        page(&app, portrait, "#180808").await;
        page(&app, "/film", "#060608").await;
        page(&app, "/contact", "#060608").await;
        refresh()?;
        assert_eq!(page(&app, "/featured", "#180808").await, red);
        assert_eq!(CHECKS.get(), 1, "one decode on admission only");
        let warm = router_with(AppState::new(&cfg, content.clone(), 2026)?);
        assert_eq!(page(&warm, "/", "#180808").await, red);
        assert!(!fs::read_to_string(cfg.cache_dir.join("manifest.json"))?.contains("tint"));
        fs::write(&cover, solid([20, 20, 220, 255]))?;
        refresh()?;
        page(&app, "/", "#060608").await;
        generate("featured/2.png")?;
        refresh()?;
        page(&app, "/", "#080818").await;
        page(&app, portrait, "#080818").await;
        fs::write(&cover, solid([128, 128, 128, 255]))?;
        generate("featured/2.png")?;
        refresh()?;
        page(&app, "/", "#060608").await;
        fs::remove_file(&cover)?;
        refresh()?;
        page(&app, "/", "#081808").await;
        Ok(())
    }

    // Keep the responsive ladder deterministic without running background
    // jobs while the browsers are selecting sources.
    #[tokio::test]
    #[ignore = "requires Node, Playwright and its browsers"]
    async fn viewer_zoom_browsers() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let (cfg, content) = crate::startup_at(&Env::empty(), dir.path()).expect("config");
        let film = cfg.photos_dir.join("film");
        fs::create_dir_all(&film)?;
        let solid = |w, h| RgbaImage::from_pixel(w, h, Rgba([100, 80, 40, 255]));
        let original = png(&solid(3000, 2000));
        fs::write(film.join("1 blue.png"), &original)?;
        fs::write(film.join("2.png"), &original)?;
        fs::write(film.join("3.png"), png(&solid(4500, 3000)))?;
        fs::write(film.join("4.png"), &original)?;
        let still = "featured/blue.avif";
        fs::create_dir_all(cfg.photos_dir.join("featured"))?;
        fs::write(
            cfg.photos_dir.join(still),
            encode(&solid(2500, 100), "avif")?,
        )?;
        let library = Library::scan(&cfg, None, None)?;
        for (w, format) in [(400, "webp"), (400, "avif"), (DETAIL, "webp")] {
            Job {
                path: still.into(),
                source: library.photos[still].source,
                w,
                format,
            }
            .run(&library)?;
        }
        for w in [400, 800] {
            let bytes = encode(&solid(w, (w * 2 + 1) / 3), "webp")?;
            for file in ["film/1 blue.png", "film/2.png", "film/3.png"] {
                manifest::publish(&library, file, w, "webp", &bytes)?;
            }
        }
        let app = crate::router_with(crate::AppState::new(&cfg, content, 2026)?);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let status = tokio::task::spawn_blocking(move || {
            std::process::Command::new("node")
                .args(["tests/zoom.cjs", &url])
                .status()
        })
        .await?;
        server.abort();
        assert!(status?.success());
        Ok(())
    }

    pub(super) fn fixture(width: u32, height: u32, orientation: u8) -> Photo {
        Photo {
            copy_id: None,
            colour: colour::Colour::Normal,
            source: Stamp::read(&tempfile::tempfile().expect("file")).expect("stamp"),
            id: String::new(),
            width,
            height,
            orientation,
            viewer_exif: None,
            date_taken: None,
            captions: None,
            variants: vec![],
            download: None,
        }
    }

    #[test]
    fn all_exif_transforms_move_the_pixels_before_fitting() -> io::Result<()> {
        let input = png(&RgbaImage::from_fn(3, 2, |x, y| {
            Rgba([u8::try_from(3 * y + x + 1).expect("pixel"), 0, 0, 255])
        }));
        for (n, expected) in [
            (1, "123456"),
            (2, "321654"),
            (3, "654321"),
            (4, "456123"),
            (5, "142536"),
            (6, "415263"),
            (7, "635241"),
            (8, "362514"),
        ] {
            let (w, h) = if n < 5 { (3, 2) } else { (2, 3) };
            let result = resize(&input, &fixture(w, h, n), 400)?;
            let order: String = result
                .pixels()
                .map(|pixel| char::from(b'0' + pixel[0]))
                .collect();
            assert_eq!(order, expected, "orientation {n}");
        }
        Ok(())
    }

    #[test]
    fn soft_red_edge_matches_sharp_without_a_dark_fringe() -> io::Result<()> {
        let alpha = [
            0, 0, 0, 0, 0, 0, 32, 96, 159, 223, 255, 255, 255, 255, 255, 255,
        ];
        let input = png(&RgbaImage::from_fn(16, 8, |x, _| {
            let a = alpha[x as usize];
            Rgba([if a > 0 { 255 } else { 0 }, 0, 0, a])
        }));
        let result = resize(&input, &fixture(16, 8, 1), 8)?;
        // sharp(raw, {raw:{width:16,height:8,channels:4}}).resize(8,4).raw()
        for (x, a) in [0, 1, 0, 60, 195, 255, 254, 255].into_iter().enumerate() {
            let p = result.get_pixel(u32::try_from(x).expect("column"), 1);
            assert!(p[3].abs_diff(a) <= 2, "{x}: {p:?}");
            if a >= 60 {
                assert!(p[0] >= 252, "{x}: {p:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn capped_portrait_queues_one_job_per_size_and_reports_verified_totals() -> io::Result<()> {
        use std::io::Seek;

        const TALL: &[u8] = include_bytes!("../../tests/fixtures/tall.png");
        const LARGE: &[u8] = include_bytes!("../../tests/fixtures/2000.webp");
        let mut log = tempfile::tempfile()?;
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log.try_clone()?)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let dir = tempfile::tempdir()?;
        let (cfg, _) = crate::startup_at(&Env::empty(), dir.path()).expect("config");
        fs::create_dir_all(&cfg.photos_dir)?;
        fs::write(cfg.photos_dir.join("private.png"), TALL)?;
        let first = Arc::new(Library::scan(&cfg, None, None)?);
        let mut queue = Pipeline::new(1);
        queue.reconcile(first.clone(), false);
        for format in ["webp", "avif"] {
            let widths: Vec<_> = queue
                .pending
                .iter()
                .filter(|j| j.format == format)
                .map(|j| j.w)
                .collect();
            assert_eq!(widths, [400, 800, 1200]);
        }
        manifest::publish(&first, "private.png", 1200, "webp", LARGE)?;
        fs::write(cfg.cache_dir.join("unrelated.webp"), LARGE)?;
        let next = Arc::new(Library::scan(&cfg, Some(&first), None)?);
        queue.reconcile(next.clone(), false);
        assert_eq!(queue.reported, Some(CacheUsage::default()));
        queue.pending.clear();
        queue.reconcile(next.clone(), false);
        queue.reconcile(next, false);
        log.rewind()?;
        let mut text = String::new();
        log.read_to_string(&mut text)?;
        assert_eq!(text.matches("verified photo cache usage").count(), 2);
        assert!(text.contains("files=0 bytes=0"));
        assert!(text.contains(&format!("files=1 bytes={}", LARGE.len())));
        assert!(!text.contains("private.png") && !text.contains("unrelated.webp"));
        Ok(())
    }

    #[test]
    fn new_sources_lead_the_backlog_and_valid_slots_are_skipped() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let (cfg, _) = crate::startup_at(&Env::empty(), dir.path()).expect("config");
        fs::create_dir_all(&cfg.photos_dir)?;
        let input = png(&RgbaImage::new(801, 10));
        fs::write(cfg.photos_dir.join("first.png"), &input)?;
        let first = Arc::new(Library::scan(&cfg, None, None)?);
        let mut queue = Pipeline::new(1);
        queue.reconcile(first.clone(), false);
        assert_eq!(
            queue
                .pending
                .iter()
                .map(|j| (j.w, j.format))
                .collect::<Vec<_>>(),
            [(400, "webp"), (800, "webp"), (400, "avif"), (800, "avif")]
        );
        queue.pending.pop_front().expect("first job").run(&first)?;
        fs::write(cfg.photos_dir.join("new.PNG"), &input)?;
        let next = Arc::new(Library::scan(&cfg, Some(&first), None)?);
        queue.reconcile(next.clone(), false);
        assert_eq!(queue.pending.len(), 7);
        assert_eq!(queue.pending.front().expect("job").path, "new.PNG");
        queue.reconcile(next, true);
        assert_eq!(queue.pending.len(), 7);
        assert!(
            !queue
                .pending
                .iter()
                .any(|j| j.path == "first.png" && j.w == 400 && j.format == "webp")
        );
        Ok(())
    }

    pub(super) fn profiled_png(icc: Vec<u8>) -> Vec<u8> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(icc).expect("ICC");
        let pixels = RgbaImage::from_pixel(800, 32, Rgba([81, 168, 61, 153]));
        encoder
            .write_image(&pixels, 800, 32, image::ExtendedColorType::Rgba8)
            .expect("PNG");
        bytes
    }

    #[test]
    fn convert_display_p3_before_stripping_the_profile() -> io::Result<()> {
        let bytes = profiled_png(moxcms::ColorProfile::new_display_p3().encode().expect("P3"));
        let pixels = resize(&bytes, &fixture(800, 32, 1), 400)?;
        // sharp(p3).rotate().resize(400).raw() on this solid patch.
        let pixel = pixels.get_pixel(200, 8);
        for (channel, expected) in pixel.0.into_iter().zip([30, 170, 36, 153]) {
            assert!(channel.abs_diff(expected) <= 4, "{pixel:?}");
        }
        assert_eq!(pixel[3], 153);
        Ok(())
    }

    #[test]
    fn unusable_profile_keeps_the_original() {
        let bytes = profiled_png(vec![0; 256]);
        assert!(resize(&bytes, &fixture(800, 32, 1), 400).is_err());
    }

    #[test]
    fn webp_bounds_the_declared_profile_before_reading_it() -> io::Result<()> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut bytes);
        let profile = ColorProfile::new_display_p3().encode().expect("P3");
        encoder.set_icc_profile(profile).expect("ICC");
        let pixels = RgbaImage::from_pixel(800, 32, Rgba([81, 168, 61, 153]));
        encoder
            .write_image(&pixels, 800, 32, image::ExtendedColorType::Rgba8)
            .expect("WebP");
        let photo = fixture(800, 32, 1);
        let output = resize(&bytes, &photo, 400)?;
        let pixel = output.get_pixel(200, 8);
        assert!(pixel[0].abs_diff(30) <= 4, "{pixel:?}");
        assert_eq!(pixel[3], 153);

        // No profile payload follows the new header. A read would hit EOF.
        let tag = bytes.windows(4).position(|b| b == b"ICCP").expect("chunk");
        bytes[tag..tag + 4].copy_from_slice(b"JUNK");
        bytes.extend_from_slice(b"ICCP");
        bytes.extend_from_slice(&(4 * 1024 * 1024 + 1_u32).to_le_bytes());
        let length = u32::try_from(bytes.len() - 8).expect("small fixture");
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        let err = resize(&bytes, &photo, 400).expect_err("oversized ICC");
        assert_eq!(err.kind(), io::ErrorKind::FileTooLarge, "{err}");
        Ok(())
    }
}
