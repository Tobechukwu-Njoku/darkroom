//! One generation owns the source stamps, validated representations and listings.
//! Disk data can suggest variants, never new source paths or arbitrary cache paths.
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufReader, Read, Seek, Write},
    path::PathBuf,
};

use axum::body::Bytes;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    files::{self, Stamp},
    is_image, metadata,
};
use crate::Config;

pub(super) const LADDER: [u32; 6] = [400, 800, 1200, 1600, 2000, 2400];
const INDEX: &str = "manifest.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Variant {
    pub w: u32,
    pub format: String,
    pub file: String,
    pub hash: String,
    pub bytes: u64,
    #[serde(skip)]
    pub stamp: Option<Stamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Photo {
    pub source: Stamp,
    pub width: u32,
    pub height: u32,
    pub orientation: u8,
    pub variants: Vec<Variant>,
}

pub(super) fn digest(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hex(data: &[u8]) -> String {
    format!("{:x}", Bytes::copy_from_slice(data))
}

pub(super) fn source_key(path: &str, stamp: Stamp) -> String {
    digest(&serde_json::to_vec(&("v3", path, stamp)).expect("serializable source"))
}

impl Photo {
    pub fn landscape(&self) -> bool {
        f64::from(self.width) > f64::from(self.height) * 1.1
    }

    // The ladder label is the requested box width. On a tall portrait
    // the height cap can shrink even a source narrower than the label.
    fn fit(&self, w: u32) -> (u32, u32) {
        let h = w.max(2400);
        let scaled = |side: u32, limit: u32, original: u32| {
            let n = u64::from(side) * u64::from(limit) + u64::from(original / 2);
            u32::try_from(n / u64::from(original))
                .expect("bounded by box")
                .max(1)
        };
        if self.width <= w && self.height <= h {
            (self.width, self.height)
        } else if u64::from(w) * u64::from(self.height) <= u64::from(h) * u64::from(self.width) {
            (w, scaled(self.height, w, self.width))
        } else {
            (scaled(self.width, h, self.height), h)
        }
    }

    fn filename(&self, path: &str, variant: &Variant) -> Option<String> {
        if !LADDER.contains(&variant.w) || !matches!(variant.format.as_str(), "webp" | "avif") {
            return None;
        }
        let file = format!(
            "v3-{}-{}.{}",
            source_key(path, self.source),
            variant.w,
            variant.format
        );
        (file == variant.file).then_some(file)
    }
}

type Index = BTreeMap<String, Photo>;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Library {
    pub(super) root: PathBuf,
    pub(super) locale: Option<String>,
    pub(super) cache: PathBuf,
    pub(super) photos: Index,
    pub(super) directories: BTreeMap<String, Vec<(String, bool)>>,
}

impl Library {
    pub(crate) fn scan(cfg: &Config, previous: Option<&Self>) -> io::Result<Self> {
        let mut library = Self {
            root: cfg.photos_dir.clone(),
            locale: cfg.photo_locale.clone(),
            cache: cfg.cache_dir.clone(),
            ..Self::default()
        };
        match files::root(&library.root) {
            Ok(root) => library.walk(&root, previous)?,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(e),
        }
        if let Err(error) = library.reconcile(previous) {
            tracing::warn!("cannot update photo cache: {error}");
        }
        Ok(library)
    }

    fn walk(&mut self, root: &File, previous: Option<&Self>) -> io::Result<()> {
        let mut pending = vec![String::new()];
        while let Some(folder) = pending.pop() {
            let dir = if folder.is_empty() {
                root.try_clone()?
            } else {
                match files::subdirectory(root, &folder) {
                    Ok(dir) => dir,
                    // A disappearing or unreadable subtree cannot block unrelated galleries.
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::NotFound
                                | io::ErrorKind::NotADirectory
                                | io::ErrorKind::PermissionDenied
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            };
            let entries = files::visible(&dir)?;
            for (name, directory) in &entries {
                let path = if folder.is_empty() {
                    name.clone()
                } else {
                    format!("{folder}/{name}")
                };
                if *directory {
                    pending.push(path);
                } else if is_image(name)
                    && let Ok(file) = files::open(&dir, name, false)
                {
                    let stamp = Stamp::read(&file)?;
                    let old = previous
                        .and_then(|p| p.photos.get(&path))
                        .filter(|p| p.source == stamp);
                    let (width, height, orientation) = old.map_or_else(
                        || metadata::dimensions(&file).unwrap_or((0, 0, 1)),
                        |p| (p.width, p.height, p.orientation),
                    );
                    if Stamp::read(&file)? == stamp {
                        self.photos.insert(
                            path,
                            Photo {
                                source: stamp,
                                width,
                                height,
                                orientation,
                                variants: vec![],
                            },
                        );
                    }
                }
            }
            self.directories.insert(folder, entries);
        }
        Ok(())
    }

    fn reconcile(&mut self, previous: Option<&Self>) -> io::Result<()> {
        if self.directories.is_empty() && !self.cache.exists() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.cache)?;
        let cache = files::root(&self.cache)?;
        let stored = match files::open(&cache, INDEX, false) {
            Ok(file) => serde_json::from_reader::<_, Index>(BufReader::new(file)).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if let Some(index) = &stored {
            for (path, old) in index {
                let Some(photo) = self
                    .photos
                    .get_mut(path)
                    .filter(|p| p.source == old.source && p.width > 0)
                else {
                    continue;
                };
                let prior = previous.and_then(|p| p.photos.get(path));
                for variant in &old.variants {
                    if let Some(file) = photo.filename(path, variant)
                        && let Ok(stamp) =
                            verify(&cache, &file, variant, prior, photo.fit(variant.w))
                    {
                        photo.variants.push(Variant {
                            stamp: Some(stamp),
                            ..variant.clone()
                        });
                    }
                }
                photo.variants.sort_by_key(|v| (v.w, v.format != "webp"));
                photo
                    .variants
                    .dedup_by(|a, b| a.w == b.w && a.format == b.format);
            }
        }
        let data = serde_json::to_vec(&self.photos)?;
        if stored
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()?
            .as_ref()
            != Some(&data)
        {
            persist(&cache, &data)?;
        }
        // Only reap our own v3 keys when a source changes or disappears.
        // Never unlink a path supplied by JSON, even on a cache hit.
        if let Some(index) = stored {
            for (path, old) in &index {
                if self
                    .photos
                    .get(path)
                    .is_none_or(|photo| photo.source != old.source)
                {
                    for variant in &old.variants {
                        if let Some(file) = old.filename(path, variant) {
                            let _ = fs::unlinkat(&cache, file, AtFlags::empty());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn verify(
    cache: &File,
    name: &str,
    variant: &Variant,
    prior: Option<&Photo>,
    size: (u32, u32),
) -> io::Result<Stamp> {
    let mut file = files::open(cache, name, false)?;
    let stamp = Stamp::read(&file)?;
    if stamp.size != variant.bytes || stamp.size == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if prior.is_some_and(|photo| {
        photo
            .variants
            .iter()
            .any(|v| v.file == name && v.hash == variant.hash && v.stamp == Some(stamp))
    }) {
        return Ok(stamp);
    }
    let mut reader = BufReader::new(&file);
    let kind = imagesize::reader_type(&mut reader).map_err(io::Error::other)?;
    let dimensions = kind.reader_size(&mut reader).map_err(io::Error::other)?;
    if !matches!(
        (kind, variant.format.as_str()),
        (imagesize::ImageType::Webp, "webp") | (imagesize::ImageType::Heif(_), "avif")
    ) || (dimensions.width, dimensions.height) != (size.0 as usize, size.1 as usize)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buf = [0; 8192];
    loop {
        let len = file.read(&mut buf)?;
        if len == 0 {
            break;
        }
        hash.update(&buf[..len]);
    }
    if hex(&hash.finalize()) != variant.hash || Stamp::read(&file)? != stamp {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(stamp)
}

fn persist(cache: &File, bytes: &[u8]) -> io::Result<()> {
    let temp = format!(
        ".manifest-{}-{}.tmp",
        std::process::id(),
        time::OffsetDateTime::now_utc().unix_timestamp_nanos()
    );
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
    let mut file = File::from(fs::openat(cache, &temp, flags, Mode::RUSR | Mode::WUSR)?);
    let result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::renameat(cache, &temp, cache, INDEX)?;
        cache.sync_all()
    })();
    if result.is_err() {
        let _ = fs::unlinkat(cache, &temp, AtFlags::empty());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_inside_respects_both_limits_without_upscaling() {
        let file = tempfile::tempfile().expect("source");
        let source = Stamp::read(&file).expect("stat");
        for (width, height, w, expected) in [
            (1800, 3600, 2000, (1200, 2400)),
            (600, 900, 1200, (600, 900)),
            (1500, 1000, 800, (800, 533)),
            (1000, 1500, 400, (400, 600)),
            (1, 3000, 400, (1, 2400)),
            (4000, 4000, 1600, (1600, 1600)),
        ] {
            let photo = Photo {
                source,
                width,
                height,
                orientation: 1,
                variants: vec![],
            };
            assert_eq!(photo.fit(w), expected);
        }
    }
}
