//! One generation owns the source stamps, validated representations and listings.
//! Disk data can suggest variants, never new source paths or arbitrary cache paths.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    io::{self, BufReader, Read, Seek, Write},
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::Arc,
};

use axum::body::Bytes;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    captions::Captions,
    files::{self, Entry, Stamp},
    inspection, is_image, metadata, webp,
};
use crate::Config;

pub(super) const LADDER: [u32; 6] = [400, 800, 1200, 1600, 2000, 2400];
// A separate WebP for protected zoom, outside the responsive source list.
pub(super) const DETAIL: u32 = 3840;
const INDEX: &str = "manifest.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Variant {
    pub w: u32,
    pub format: String,
    pub file: String,
    pub hash: String,
    pub bytes: u64,
    #[serde(skip)]
    pub stamp: Option<Stamp>,
    // Derived only from verified pixels. Never trust or persist a disk colour.
    #[serde(skip)]
    pub tint: Option<[u8; 3]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Photo {
    pub source: Stamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watermark: Option<String>,
    // Only the open original can supply this, never the on-disk cache.
    #[serde(skip)]
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub orientation: u8,
    // None means inspection was disabled. Cache an empty result too, so a
    // missing or unreadable EXIF block isn't scanned again on every refresh.
    #[serde(skip)]
    pub viewer_exif: Option<String>,
    #[serde(skip)]
    pub captions: Option<Captions>,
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
    fn cache_key(&self, path: &str) -> String {
        match &self.watermark {
            Some(mark) => digest(
                &serde_json::to_vec(&(source_key(path, self.source), mark)).expect("cache key"),
            ),
            None => source_key(path, self.source),
        }
    }

    fn same_generation(&self, other: &Self) -> bool {
        self.source == other.source && self.watermark == other.watermark
    }

    pub fn landscape(&self) -> bool {
        f64::from(self.width) > f64::from(self.height) * 1.1
    }

    // The ladder label is the requested box width. On a tall portrait
    // the height cap can shrink even a source narrower than the label.
    pub(super) fn fit(&self, w: u32) -> (u32, u32) {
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
}

type Index = BTreeMap<String, Photo>;

// Keep the existing top-level photo keys. Dotfiles can never be gallery paths.
#[derive(Default, Serialize, Deserialize)]
struct DiskIndex {
    #[serde(default, rename = ".v2-swept")]
    swept: bool,
    #[serde(flatten)]
    photos: Index,
}

// Only successful WebP decodes. A removed rung retains no path or serving
// authority here. Re-admission always hashes the newly opened file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DecodedWebp {
    hash: [u8; 32],
    size: (u32, u32),
    result: webp::Decoded,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WebpHistory {
    automatic: bool,
    entries: VecDeque<DecodedWebp>,
}

// A bind mount can expose the same directory at unrelated absolute paths.
// Identify the open directory, not the path used to reach it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct DirectoryId(u64, u64);

impl DirectoryId {
    fn read(dir: &File) -> io::Result<Self> {
        let info = dir.metadata()?;
        Ok(Self(info.dev(), info.ino()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mounts {
    photos: DirectoryId,
    cache: DirectoryId,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Library {
    pub(super) watermark: Option<Arc<super::Watermark>>,
    pub(super) root: PathBuf,
    pub(super) locale: Option<String>,
    pub(super) cache: PathBuf,
    pub(super) photos: Index,
    photo_dirs: BTreeSet<DirectoryId>,
    verified: Option<Mounts>,
    ready: bool,
    pub(super) directories: BTreeMap<String, Vec<(String, Entry)>>,
    incomplete: BTreeSet<String>,
    decoded: WebpHistory,
}

impl Library {
    pub(crate) fn protected(&self) -> bool {
        self.watermark.as_ref().is_some_and(|m| m.protect)
    }

    pub(crate) fn scan(
        cfg: &Config,
        previous: Option<&Self>,
        writes: Option<&super::Writes>,
    ) -> io::Result<Self> {
        let candidate = writes.and_then(super::Writes::take_candidate);
        let mut library =
            Self::scan_with(cfg, previous, writes, |file| metadata::dimensions(file))?;
        // A producer may finish a derivative well before it commits the
        // manifest. Only spend spare work on a no-change scan, outside the
        // producer lock. A lost hint costs a normal decode on admission.
        if let Some(path) = candidate
            && path.parent() == Some(library.cache.as_path())
            && let Some(name) = path.file_name().and_then(|s| s.to_str())
            && Some(&library) == previous
        {
            library.precheck(name);
        }
        Ok(library)
    }

    fn precheck(&mut self, name: &str) {
        let Some((key, width)) = name
            .strip_prefix("v3-")
            .and_then(|s| s.strip_suffix(".webp"))
            .and_then(|s| s.split_once('-'))
        else {
            return;
        };
        let Some(w) = width.parse::<u32>().ok().filter(|w| LADDER.contains(w)) else {
            return;
        };
        if key.len() != 64 || width != w.to_string() {
            return;
        }
        let Some((_, photo)) = self
            .photos
            .iter()
            .find(|(path, p)| p.width > 0 && p.cache_key(path) == key)
        else {
            return;
        };
        if photo.variants.iter().any(|v| v.file == name) {
            return;
        }
        let Ok(mut file) = files::root(&self.cache).and_then(|dir| files::open(&dir, name, false))
        else {
            return;
        };
        let Ok(stamp) = Stamp::read(&file) else {
            return;
        };
        // The history holds only content and dimensions. Even a successful
        // precheck grants no authority to serve this file or change the page.
        let _ = check_webp(&mut file, stamp, photo.fit(w), None, &mut self.decoded);
    }

    fn scan_with(
        cfg: &Config,
        previous: Option<&Self>,
        writes: Option<&super::Writes>,
        mut probe: impl FnMut(&File) -> io::Result<Option<metadata::Dimensions>>,
    ) -> io::Result<Self> {
        let mut library = Self {
            watermark: cfg.appearance.watermark()?,
            decoded: previous.map_or_else(
                || WebpHistory {
                    automatic: cfg.appearance.automatic(),
                    ..WebpHistory::default()
                },
                |p| p.decoded.clone(),
            ),
            root: cfg.photos_dir.clone(),
            locale: cfg.photo_locale.clone(),
            cache: cfg.cache_dir.clone(),
            ..Self::default()
        };
        // A missing mount gives no information about the fate of its files.
        let root = match files::root(&library.root) {
            Ok(root) => root,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::NotADirectory
                        | io::ErrorKind::PermissionDenied
                ) =>
            {
                library.incomplete.insert(String::new());
                return Ok(library);
            }
            Err(e) => return Err(e),
        };
        // A failed photo probe leaves the directory inventory intact. An
        // unclassified entry or unreadable directory may hide a cache alias.
        let mut complete = true;
        let incomplete = &mut library.incomplete;
        let mut pending = vec![String::new()];
        while let Some(folder) = pending.pop() {
            let dir = if folder.is_empty() {
                root.try_clone()
            } else {
                files::subdirectory(&root, &folder)
            };
            let Ok(dir) = dir else {
                complete = false;
                incomplete.insert(folder);
                continue;
            };
            library.photo_dirs.insert(DirectoryId::read(&dir)?);
            let child = |name: &str| {
                if folder.is_empty() {
                    name.to_owned()
                } else {
                    format!("{folder}/{name}")
                }
            };
            let Ok(entries) = files::visible(&dir, |name| {
                complete = false;
                incomplete.insert(child(name));
            }) else {
                complete = false;
                incomplete.insert(folder);
                continue;
            };
            for (name, entry) in &entries {
                let path = child(name);
                if *entry == Entry::Directory {
                    pending.push(path);
                } else if is_image(name) {
                    let mark = library.watermark.as_ref().map(|m| &m.id);
                    let old = previous
                        .and_then(|p| p.photos.get(&path))
                        .filter(|p| p.watermark.as_ref() == mark);
                    match discover(&dir, name, &path, old, writes, cfg, &mut probe) {
                        Ok(mut photo) => {
                            photo.watermark = mark.cloned();
                            library.photos.insert(path, photo);
                        }
                        Err(_) => {
                            incomplete.insert(path);
                        }
                    }
                }
            }
            library.directories.insert(folder, entries);
        }
        if !incomplete.contains("")
            && let Err(error) = library.reconcile(
                writes,
                DirectoryId::read(&root)?,
                complete,
                previous.and_then(|p| p.verified),
            )
        {
            // discover retained only variants verified for the same source.
            // Serving also checks each open variant against its verified stamp.
            tracing::warn!("cannot update photo cache: {error}");
        }
        Ok(library)
    }

    pub(super) fn uncertain(&self, path: &str) -> bool {
        self.incomplete.contains("")
            || self.incomplete.contains(path)
            || path
                .match_indices('/')
                .any(|(i, _)| self.incomplete.contains(&path[..i]))
    }

    pub(super) fn cache_ready(&self) -> bool {
        self.ready
    }

    fn reconcile(
        &mut self,
        writes: Option<&super::Writes>,
        photos: DirectoryId,
        complete: bool,
        previous: Option<Mounts>,
    ) -> io::Result<()> {
        self.ready = false;
        self.verified = None;
        // On a partial scan only an already verified pair can reconcile
        // healthy siblings. Never create a directory to test its identity.
        if complete {
            std::fs::create_dir_all(&self.cache)?;
        } else if previous.is_none() {
            return Ok(());
        }
        let cache = files::root(&self.cache)?;
        let id = DirectoryId::read(&cache)?;
        let mounts = Mounts { photos, cache: id };
        if !complete && previous != Some(mounts) {
            return Ok(());
        }
        // Never treat uploaded photographs as cache entries (or recursively
        // discover our own outputs) on an overlapping mount.
        if self.photo_dirs.contains(&id)
            || self
                .cache
                .canonicalize()?
                .starts_with(self.root.canonicalize()?)
        {
            return Err(io::Error::other(
                "cache must be outside the photos directory",
            ));
        }
        // Keep verification across lock contention, but only authorize
        // workers once this scan has reconciled the manifest.
        self.verified = Some(mounts);
        // All producers take this same exclusive directory lock before reading
        // the latest index, through atomic replacement and cleanup. Locking the
        // manifest inode itself would lose exclusion on rename. Never wait on
        // the producer here. Keep serving verified matches, publish healthy
        // changes and schedule another scan even if no further events arrive.
        match cache.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => {
                if let Some(writes) = writes {
                    writes.retry_cache();
                }
                return Ok(());
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        let (stamp, disk) = read_disk(&cache)?;
        let stored = disk.photos;
        let mut next = self.photos.clone();
        for (path, photo) in &mut next {
            photo.variants.clear();
            if let Some(old) = stored
                .get(path)
                .filter(|old| old.same_generation(photo) && photo.width > 0)
            {
                photo.load_variants(path, &cache, old, &self.photos[path], &mut self.decoded);
            }
        }
        let mut obsolete = Vec::new();
        for (path, old) in &stored {
            if next.get(path).is_some_and(|p| p.same_generation(old)) {
                continue;
            }
            // Exclude uncertain sources from public discovery, but carry their
            // records forward on disk when independent galleries change.
            if self.uncertain(path) || !self.confirmed(path) {
                next.insert(path.clone(), old.clone());
            } else {
                obsolete.push(old.cache_key(path));
            }
        }
        if !disk.swept {
            sweep_v2(&cache)?;
        }
        let index = DiskIndex {
            swept: true,
            photos: next,
        };
        if !disk.swept || serde_json::to_vec(&stored)? != serde_json::to_vec(&index.photos)? {
            persist(&cache, &serde_json::to_vec(&index)?, stamp)?;
        }
        let mut next = index.photos;
        for (path, photo) in &mut self.photos {
            if let Some(mut record) = next
                .remove(path)
                .filter(|record| record.same_generation(photo))
            {
                // Unreadable candidates are retained only on disk for retry.
                record.variants.retain(|v| v.stamp.is_some());
                photo.variants = record.variants;
            }
        }
        self.ready = true;
        for key in obsolete {
            // A rejected corrupt variant is no longer listed. Derive the finite
            // set of owned names, never a pathname supplied by the manifest.
            for w in LADDER.into_iter().chain([DETAIL]) {
                for format in ["webp", "avif"] {
                    let file = format!("v3-{key}-{w}.{format}");
                    if let Err(e) = fs::unlinkat(&cache, file, AtFlags::empty())
                        && e != rustix::io::Errno::NOENT
                    {
                        tracing::warn!("cannot remove obsolete photo variant: {e}");
                    }
                }
            }
        }
        Ok(())
    }

    fn confirmed(&self, path: &str) -> bool {
        // Check the configured root separately: ENOENT opening it is a lost mount.
        let Ok(root) = files::root(&self.root) else {
            return false;
        };
        if let Some(photo) = self.photos.get(path) {
            return files::relative(&root, path)
                .and_then(|file| Stamp::read(&file))
                .is_ok_and(|s| s == photo.source);
        }
        // A regular file can replace a whole gallery. ENOTDIR also occurs
        // for symlinks and races, so re-open the first blocking component
        // and require the regular file identity from this scan.
        if let Some((end, _)) = path
            .match_indices('/')
            .find(|(end, _)| !self.directories.contains_key(&path[..*end]))
        {
            let ancestor = &path[..end];
            let (parent, name) = ancestor.rsplit_once('/').unwrap_or(("", ancestor));
            if let Some(entries) = self.directories.get(parent)
                && let Ok(i) = entries.binary_search_by(|(n, _)| n.as_str().cmp(name))
                && let entry @ Entry::Regular { .. } = entries[i].1
            {
                return files::relative(&root, ancestor)
                    .and_then(|file| entry.matches(&file))
                    .unwrap_or(false);
            }
        }
        match files::relative_type(&root, path) {
            Err(e) => e.kind() == io::ErrorKind::NotFound,
            Ok(fs::FileType::Directory) => self.directories.contains_key(path),
            Ok(_) => false,
        }
    }
}

fn discover(
    dir: &File,
    name: &str,
    path: &str,
    previous: Option<&Photo>,
    writes: Option<&super::Writes>,
    cfg: &Config,
    probe: &mut impl FnMut(&File) -> io::Result<Option<metadata::Dimensions>>,
) -> io::Result<Photo> {
    let mut file = files::open(dir, name, false)?;
    let source = Stamp::read(&file)?;
    let old = previous.filter(|p| p.source == source);
    if writes.is_some_and(|w| !w.ready(path, source, old.is_some(), &file)) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if let Some(old) = old.filter(|p| {
        p.viewer_exif.is_some() == cfg.show_exif && p.captions.is_some() == cfg.show_photo_captions
    }) {
        return Ok(old.clone());
    }
    let (width, height, orientation) = probe(&file)?.unwrap_or((0, 0, 1));
    let id = if width > 0 {
        original_id(&mut file, source)?
    } else {
        String::new()
    };
    let metadata = if cfg.show_exif || cfg.show_photo_captions {
        inspection::extract(&file, cfg.show_photo_captions).unwrap_or_default()
    } else {
        inspection::Metadata::default()
    };
    let viewer_exif = cfg
        .show_exif
        .then(|| super::viewer::settings(metadata.exif.as_ref()));
    if Stamp::read(&file)? != source {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Photo {
        source,
        watermark: None,
        id,
        width,
        height,
        orientation,
        viewer_exif,
        captions: cfg.show_photo_captions.then_some(metadata.captions),
        variants: vec![],
    })
}

// Renumbering changes the name and ctime. The file identity keeps separate
// copies distinct, while the bytes distinguish even same-size edits with
// restored mtimes. Only newly discovered or changed originals need a read.
fn original_id(file: &mut File, source: Stamp) -> io::Result<String> {
    let (dev, ino) = source.identity();
    let mut hash = Sha256::new();
    hash.update(dev.to_le_bytes());
    hash.update(ino.to_le_bytes());
    file.rewind()?;
    let mut reader = file.take(source.size);
    let mut buf = [0; 8192];
    while reader.limit() > 0 {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        hash.update(&buf[..n]);
    }
    Ok(hex(&hash.finalize()[..16]))
}

impl Photo {
    fn load_variants(
        &mut self,
        path: &str,
        cache: &File,
        stored: &Self,
        prior: &Self,
        decoded: &mut WebpHistory,
    ) {
        // Record conflicts before opening any file.
        // Sort by width and put WebP first at a tie.
        let mut slots = BTreeMap::new();
        for variant in &stored.variants {
            let detail =
                self.watermark.is_some() && variant.w == DETAIL && variant.format == "webp";
            if !detail
                && (!LADDER.contains(&variant.w)
                    || !matches!(variant.format.as_str(), "webp" | "avif"))
            {
                continue;
            }
            slots
                .entry((variant.w, variant.format != "webp"))
                .and_modify(|slot| {
                    if *slot != Some(variant) {
                        *slot = None;
                    }
                })
                .or_insert(Some(variant));
        }
        for variant in slots.into_values().flatten() {
            let file = format!(
                "v3-{}-{}.{}",
                self.cache_key(path),
                variant.w,
                variant.format
            );
            if file != variant.file {
                continue;
            }
            match verify(cache, &file, variant, prior, self.fit(variant.w), decoded) {
                Ok((stamp, tint)) => self.variants.push(Variant {
                    stamp: Some(stamp),
                    tint,
                    ..variant.clone()
                }),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound
                            | io::ErrorKind::InvalidData
                            | io::ErrorKind::UnexpectedEof
                            | io::ErrorKind::InvalidInput
                    ) || e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {}
                // Keep the producer's record without a verified stamp. It
                // cannot enter the public ladder or stop other verification.
                Err(_) => self.variants.push(variant.clone()),
            }
        }
    }
}

const MAX_INDEX: u64 = 16 * 1024 * 1024;

#[cfg(test)]
fn read_index(cache: &File) -> io::Result<(Option<Stamp>, Index)> {
    read_disk(cache).map(|(stamp, disk)| (stamp, disk.photos))
}

fn read_disk(cache: &File) -> io::Result<(Option<Stamp>, DiskIndex)> {
    let file = match files::open(cache, INDEX, false) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((None, DiskIndex::default())),
        Err(e) => return Err(e),
    };
    let stamp = Stamp::read(&file)?;
    if stamp.size > MAX_INDEX {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    (&file).take(MAX_INDEX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != stamp.size || Stamp::read(&file)? != stamp {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let index: DiskIndex = serde_json::from_slice(&bytes)?;
    if index.photos.iter().any(|(path, p)| {
        !is_image(path)
            || !path.split('/').all(files::valid)
            || !(1..=8).contains(&p.orientation)
            || (p.width == 0) != (p.height == 0)
    }) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((Some(stamp), index))
}

fn invalid_header(error: imagesize::ImageError) -> io::Error {
    match error {
        imagesize::ImageError::IoError(e) => e,
        _ => io::ErrorKind::InvalidData.into(),
    }
}

#[cfg(test)]
thread_local! {
    static VERIFY_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn verify(
    cache: &File,
    name: &str,
    variant: &Variant,
    prior: &Photo,
    size: (u32, u32),
    decoded: &mut WebpHistory,
) -> io::Result<(Stamp, Option<[u8; 3]>)> {
    #[cfg(test)]
    VERIFY_CALLS.set(VERIFY_CALLS.get() + 1);
    let mut file = files::open(cache, name, false)?;
    let stamp = Stamp::read(&file)?;
    if stamp.size != variant.bytes || stamp.size == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if let Some(known) = prior
        .variants
        .iter()
        .find(|v| v.file == name && v.hash == variant.hash && v.stamp == Some(stamp))
    {
        return Ok((stamp, known.tint));
    }
    // Even a valid full-size WebP with matching manifest hash must not
    // reproduce the original bytes. Use the source identity for both reads.
    if prior.watermark.is_some() && stamp.size == prior.source.size {
        if original_id(&mut file, prior.source)? == prior.id {
            return Err(io::ErrorKind::InvalidData.into());
        }
        file.rewind()?;
    }
    if variant.format == "webp" {
        let result = check_webp(&mut file, stamp, size, Some(&variant.hash), decoded)?;
        let tint = if variant.w == LADDER[0] {
            result.tint
        } else {
            None
        };
        return Ok((stamp, tint));
    }
    let mut reader = BufReader::new(&file);
    let kind = imagesize::reader_type(&mut reader).map_err(invalid_header)?;
    if variant.format != "avif"
        || kind != imagesize::ImageType::Heif(imagesize::Compression::Av1)
        || !super::avif::geometry(&mut reader, super::avif::Check::Derivative)?
            .is_some_and(|g| g.matches_derivative(size))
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
    Ok((stamp, None))
}

fn check_webp(
    file: &mut File,
    stamp: Stamp,
    size: (u32, u32),
    expected: Option<&str>,
    decoded: &mut WebpHistory,
) -> io::Result<webp::Decoded> {
    // Read, hash and validate one bounded snapshot. Never pass mutable
    // file-backed input to a decoder after inspecting its dimensions.
    let length = usize::try_from(stamp.size)
        .ok()
        .filter(|n| *n <= 32 * 1024 * 1024)
        .ok_or(io::ErrorKind::InvalidData)?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes)?;
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    if expected.is_some_and(|expected| hex(&hash) != expected) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Equal fitted sizes can occur at different ladder widths for tall photos.
    // Key sampling by pixel size so prechecks and cache hits agree.
    let known = decoded
        .entries
        .iter()
        .find(|v| v.hash == hash && v.size == size);
    let result = if let Some(known) = known {
        known.result
    } else {
        webp::validate(&bytes, size, decoded.automatic && size.0 <= LADDER[0])
            .ok_or(io::ErrorKind::InvalidData)?
    };
    if Stamp::read(file)? != stamp {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if known.is_none() {
        if decoded.entries.len() == 256 {
            decoded.entries.pop_front();
        }
        decoded
            .entries
            .push_back(DecodedWebp { hash, size, result });
    }
    Ok(result)
}

fn sweep_v2(cache: &File) -> io::Result<()> {
    let mut count = 0_u64;
    let mut bytes = 0_u64;
    for item in fs::Dir::read_from(cache)? {
        let item = item?;
        let name = item.file_name();
        let Some(key) = name.to_bytes().strip_suffix(b".webp") else {
            continue;
        };
        if key.len() != 32 || !key.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            continue;
        }
        let stat = fs::statat(cache, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if fs::FileType::from_raw_mode(stat.st_mode) == fs::FileType::RegularFile {
            fs::unlinkat(cache, name, AtFlags::empty())?;
            count += 1;
            bytes = bytes.saturating_add(stat.st_size.unsigned_abs());
        }
    }
    tracing::info!(count, bytes, "removed old v2 photo cache entries");
    Ok(())
}

pub(super) fn publish(
    library: &Library,
    path: &str,
    w: u32,
    format: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let photo = &library.photos[path];
    let cache = files::root(&library.cache)?;
    // A replacement directory may even carry a copy of the manifest.
    // Only publish through the directory this generation reconciled.
    let root = files::root(&library.root)?;
    let mounts = Mounts {
        photos: DirectoryId::read(&root)?,
        cache: DirectoryId::read(&cache)?,
    };
    if !library.ready || Some(mounts) != library.verified {
        return Err(io::Error::other("photo cache changed during encoding"));
    }
    cache.lock()?;
    let (stamp, mut disk) = read_disk(&cache)?;
    let Some(record) = disk
        .photos
        .get_mut(path)
        .filter(|p| p.same_generation(photo))
    else {
        return Ok(());
    };
    // A different producer may have finished this slot while we encoded.
    if record
        .variants
        .iter()
        .any(|v| v.w == w && v.format == format)
    {
        return Ok(());
    }
    let file = format!("v3-{}-{w}.{format}", photo.cache_key(path));
    if Stamp::read(&files::relative(&root, path)?)? != photo.source {
        return Ok(());
    }
    // A crash between renames leaves a complete but unlisted file. A
    // retry may replace that file, never trust or serve it by name alone.
    atomic_write(&cache, bytes, |temp| {
        fs::renameat(&cache, temp, &cache, &file)?;
        Ok(())
    })?;
    record.variants.push(Variant {
        w,
        format: format.to_owned(),
        file,
        hash: digest(bytes),
        bytes: bytes.len() as u64,
        stamp: None,
        tint: None,
    });
    record.variants.sort_by_key(|v| (v.w, v.format != "webp"));
    persist(&cache, &serde_json::to_vec(&disk)?, stamp)
}

fn persist(cache: &File, bytes: &[u8], original: Option<Stamp>) -> io::Result<()> {
    if bytes.len() as u64 > MAX_INDEX {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    atomic_write(cache, bytes, |temp| {
        if let Some(expected) = original {
            if Stamp::read(&files::open(cache, INDEX, false)?)? != expected {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            fs::renameat(cache, temp, cache, INDEX)?;
        } else {
            fs::renameat_with(cache, temp, cache, INDEX, fs::RenameFlags::NOREPLACE)?;
        }
        Ok(())
    })
}

fn atomic_write(
    cache: &File,
    bytes: &[u8],
    commit: impl FnOnce(&str) -> io::Result<()>,
) -> io::Result<()> {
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
        commit(&temp)?;
        cache.sync_all()
    })();
    if result.is_err() {
        let _ = fs::unlinkat(cache, &temp, AtFlags::empty());
    }
    result
}

#[cfg(test)]
mod tests;
