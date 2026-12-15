//! A single queue per watcher. Rayon only sees work for the available
//! slots, so a live drop can overtake even a large cold-start backlog.
use std::{
    collections::VecDeque,
    io::{self, Cursor, Read},
    sync::Arc,
};

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{ImageReader, RgbaImage, metadata::Orientation};
use rgb::FromSlice;
use tokio::sync::mpsc;

use super::{
    Library,
    files::{self, Stamp},
    manifest::{self, LADDER, Photo},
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
        library.photos.get(&self.path).is_some_and(|p| {
            p.source == self.source
                && !p
                    .variants
                    .iter()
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
        let pixels = resize(&bytes, &library.photos[&self.path], self.w)?;
        let output = encode(&pixels, self.format)?;
        manifest::publish(library, &self.path, self.w, self.format, &output)
    }
}

pub(crate) struct Pipeline {
    library: Arc<Library>,
    pending: VecDeque<Job>,
    running: Vec<Job>,
    limit: usize,
    send: mpsc::UnboundedSender<Job>,
    done: mpsc::UnboundedReceiver<Job>,
}

impl Pipeline {
    pub(crate) fn new(limit: usize) -> Self {
        let (send, done) = mpsc::unbounded_channel();
        Self {
            library: Arc::default(),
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
        if !library.cache_ready || (!retry && Arc::ptr_eq(&self.library, &library)) {
            return;
        }
        if retry {
            self.pending.clear();
        } else {
            self.pending.retain(|job| job.missing(&library));
        }
        let mut jobs = VecDeque::new();
        for format in ["webp", "avif"] {
            for w in LADDER {
                for (path, photo) in &library.photos {
                    if !eligible(path, photo, w) {
                        continue;
                    }
                    let job = Job {
                        path: path.clone(),
                        source: photo.source,
                        w,
                        format,
                    };
                    if (retry || !job.missing(&self.library))
                        && job.missing(&library)
                        && !self.running.contains(&job)
                    {
                        jobs.push_back(job);
                    }
                }
            }
        }
        jobs.append(&mut self.pending);
        self.pending = jobs;
        self.library = library;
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
                match std::panic::catch_unwind(|| job.run(&library)) {
                    Ok(Ok(())) => (),
                    Ok(Err(e)) => tracing::warn!("cannot generate photo variant: {e}"),
                    Err(_) => tracing::warn!("photo encoder panicked"),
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

// Bound the snapshot, decoded pixels and working buffers per worker.
// Huge, corrupt and unsupported sources retain the original route.
fn eligible(path: &str, photo: &Photo, w: u32) -> bool {
    photo.width > 0
        && photo.source.size <= 128 * 1024 * 1024
        && u64::from(photo.width) * u64::from(photo.height) <= 100_000_000
        && photo.fit(w) != (photo.width, photo.height)
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            ["jpg", "jpeg", "png", "webp"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

fn resize(bytes: &[u8], photo: &Photo, w: u32) -> io::Result<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(photo.width.max(photo.height));
    limits.max_image_height = limits.max_image_width;
    reader.limits(limits);
    let mut image = reader.decode().map_err(io::Error::other)?;
    let orientation =
        Orientation::from_exif(photo.orientation).ok_or(io::ErrorKind::InvalidData)?;
    image.apply_orientation(orientation);
    let source = image.into_rgba8();
    if source.dimensions() != (photo.width, photo.height) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let (width, height) = photo.fit(w);
    let mut output = RgbaImage::new(width, height);
    // FIR's alpha path multiplies before filtering and divides afterwards.
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3))
        .use_alpha(true);
    Resizer::new()
        .resize(&source, &mut output, &options)
        .map_err(io::Error::other)?;
    Ok(output)
}

// Pass only the oriented pixel plane. No container metadata is copied.
fn encode(image: &RgbaImage, format: &str) -> io::Result<Vec<u8>> {
    let (w, h) = image.dimensions();
    if format == "webp" {
        return webpx::EncoderConfig::new()
            .quality(80.)
            .thread_level(0)
            .encode_rgba(image, w, h, webpx::Unstoppable)
            .map_err(io::Error::other);
    }
    ravif::Encoder::new()
        .with_num_threads(Some(1))
        .with_quality(80.)
        .encode_rgba(ravif::Img::new(
            image.as_raw().as_rgba(),
            w as usize,
            h as usize,
        ))
        .map(|encoded| encoded.avif_file)
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsenv::Env;
    use image::{ImageFormat, Rgba};
    use std::fs;

    fn png(image: &RgbaImage) -> Vec<u8> {
        let mut data = Cursor::new(Vec::new());
        image
            .write_to(&mut data, ImageFormat::Png)
            .expect("fixture");
        data.into_inner()
    }

    fn fixture(width: u32, height: u32, orientation: u8) -> Photo {
        Photo {
            source: Stamp::read(&tempfile::tempfile().expect("file")).expect("stamp"),
            width,
            height,
            orientation,
            variants: vec![],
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
}
