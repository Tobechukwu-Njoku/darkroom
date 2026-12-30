//! Only offer variants when the open source still matches the rendered snapshot.
use std::{
    fs::File,
    io::{self, Read},
    os::{fd::OwnedFd, unix::fs::MetadataExt},
};

use axum::{
    body::Body,
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use percent_encoding::percent_decode_str;

use super::{
    Download, Library,
    files::{self, Stamp},
    manifest::{DETAIL, LADDER, Photo, Variant, digest, source_key},
};
use crate::{jsenv::js_trim, representation::Resource};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ImageRoute {
    Other,
    Rejected,
    Local(String),
}

impl ImageRoute {
    pub fn into_path(self) -> Option<String> {
        match self {
            Self::Local(path) => Some(path),
            Self::Other | Self::Rejected => None,
        }
    }
}

/// Match the route and decode each component once. Split on literal slashes
/// first so an escaped separator cannot change the route or directory tree.
pub(crate) fn image_route(path: &str) -> ImageRoute {
    let Some(path) = path.strip_prefix('/') else {
        return ImageRoute::Other;
    };
    let mut components = path.splitn(2, '/');
    let route: std::borrow::Cow<'_, [u8]> =
        percent_decode_str(components.next().unwrap_or_default()).into();
    // An escaped route separator cannot introduce a path component. Keep
    // these malformed local URLs out of curated tiles and preloads too.
    if let Some((prefix, tail)) = route.split_at_checked(b"images".len())
        && prefix.eq_ignore_ascii_case(b"images")
        && matches!(tail.first(), Some(b'/' | b'\\' | 0))
    {
        return ImageRoute::Rejected;
    }
    if route.as_ref() != b"images" {
        return ImageRoute::Other;
    }
    components
        .next()
        .and_then(decode_path)
        .map_or(ImageRoute::Rejected, ImageRoute::Local)
}

fn decode_path(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        // percent_decode_str passes malformed escapes through literally.
        if part.split('%').skip(1).any(|tail| {
            !tail
                .as_bytes()
                .get(..2)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        }) {
            return None;
        }
        let name = percent_decode_str(part).decode_utf8().ok()?;
        if name.starts_with('.') || name.contains(['/', '\\', '\0']) {
            return None;
        }
        parts.push(name);
    }
    Some(parts.join("/"))
}

fn width(query: &str) -> u32 {
    let Some((_, raw)) = url::form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "w")
    else {
        return 1600;
    };
    let raw = js_trim(&raw);
    let digits = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    let value = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0u32, |n, b| (10 * n + u32::from(b - b'0')).min(4000));
    if value == 0 {
        1600
    } else if raw.starts_with('-') {
        100
    } else {
        value.max(100)
    }
}

fn snapped(query: &str) -> u32 {
    let w = width(query);
    LADDER.into_iter().find(|&rung| rung >= w).unwrap_or(w)
}

fn mime(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "jxl" => "image/jxl",
        _ => "image/jpeg",
    }
}

struct Selected {
    file: File,
    stamp: Stamp,
    mime: &'static str,
    tag: String,
    cache: &'static str,
}

impl Library {
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.photos.contains_key(path)
    }

    fn open_source(&self, path: &str) -> Option<(File, Stamp, Option<&Photo>)> {
        let file = files::source(&self.root, path).ok()?;
        let stamp = Stamp::read(&file).ok()?;
        // A direct link can arrive before the debounce timer fires. Never
        // serve stale derivatives or return 304 for the previous occupant.
        let published = self.photos.get(path).filter(|photo| photo.source == stamp);
        if published.is_none() {
            super::jxl::check_extension(&file, stamp.size, path).ok()?;
        }
        Some((file, stamp, published))
    }

    pub(crate) fn source_is_current(&self, path: &str) -> bool {
        matches!(self.open_source(path), Some((_, _, Some(_))))
    }

    fn select(&self, path: &str, query: &str) -> Option<Selected> {
        let (file, stamp, published) = self.open_source(path)?;
        // A stale page can request the previous occupant before or after
        // discovery catches up. Check the appended ID before any fallback,
        // including when a curated URL already contained a query.
        if let Some((_, expected)) = url::form_urlencoded::parse(query.as_bytes())
            .filter(|(key, _)| key == "photo")
            .last()
            && published.is_none_or(|photo| photo.id != expected)
        {
            return None;
        }
        let variants = published.map_or(&[][..], |photo| photo.variants.as_slice());
        let w = snapped(query);
        let param = |name: &str| {
            url::form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == name)
                .map(|(_, value)| value)
        };
        let format = param("format");
        let hash = param("hash");
        let fallback = if hash.is_some() || self.copies.id().is_some() {
            "no-store"
        } else {
            "public, max-age=86400"
        };
        let original = param("original").is_some();
        // The unadorned URL and ?original keep their existing semantics.
        // A generated compatibility URL must never degrade to source bytes,
        // even if the requested file disappears after rendering.
        let display = !original
            && ((super::needs_webp(path) && (format.is_some() || hash.is_some()))
                || (format.as_deref() == Some("jxl") && hash.is_some()));
        let detail = display && w == DETAIL && format.as_deref() == Some("webp");
        // In protected mode even an explicit original (including zoom),
        // unknown format or out-of-range width can only select a current
        // derivative. Prefer WebP for detail and for undecorated URLs.
        // Several widths can hit the same height cap. Keep existing
        // width and hash URLs usable after redundant copies are retired.
        let equivalent = published
            .filter(|p| p.copy_id.is_none() && p.width > 0 && LADDER.contains(&w))
            .filter(|p| p.fit(w) != (p.width, p.height))
            .map(|p| p.first_width(w))
            .filter(|&first| first < w);
        let preferred = variants.iter().filter(|v| {
            !original
                && (v.w != DETAIL || detail)
                && (v.w >= w
                    || (Some(v.w) == equivalent && hash.as_ref().is_none_or(|h| h == &v.hash)))
                // Untyped links and thumbnails must work without JPEG XL.
                && format.as_ref().map_or(v.format != "jxl", |f| f == &v.format)
        });
        let prefer_copy = display || self.protected() || (!original && self.copies.id().is_some());
        let backup = variants
            .iter()
            .rev()
            .filter(|v| prefer_copy && v.format == "webp" && (original || detail || v.w != DETAIL));
        for variant in preferred.chain(backup) {
            let cache = if hash.as_deref() == Some(&variant.hash) {
                "public, max-age=31536000, immutable"
            } else {
                fallback
            };
            if let Some(selected) = self.open_variant(variant, cache) {
                return Some(selected);
            }
        }
        if display || self.protected() {
            return None;
        }
        Some(Selected {
            file,
            stamp,
            mime: mime(path),
            tag: format!("{}-{w}", source_key(path, stamp)),
            cache: fallback,
        })
    }

    fn open_variant(&self, variant: &Variant, cache: &'static str) -> Option<Selected> {
        let file = files::source(&self.cache, &variant.file).ok()?;
        let stamp = Stamp::read(&file).ok()?;
        (Some(stamp) == variant.stamp).then(|| Selected {
            file,
            stamp,
            mime: mime(&variant.file),
            tag: variant.hash.clone(),
            cache,
        })
    }

    fn attachment(&self, path: &str, mode: Download) -> Option<Selected> {
        let (file, stamp, Some(photo)) = self.open_source(path)? else {
            return None;
        };
        if !self.downloads.current() {
            return None;
        }
        match mode {
            Download::Original if self.copies.id().is_none() => Some(Selected {
                file,
                stamp,
                mime: mime(path),
                tag: photo.id.clone(),
                cache: "no-store",
            }),
            Download::Web => self.open_variant(photo.web_copy()?, "no-store"),
            _ => None,
        }
    }

    pub(crate) async fn download(
        self: std::sync::Arc<Self>,
        file: &str,
        mode: Download,
        request: &HeaderMap,
        head: bool,
    ) -> Option<Response> {
        let path = image_route(&format!("/{file}")).into_path()?;
        let (selected, name) = tokio::task::spawn_blocking(move || {
            let selected = self.attachment(&path, mode)?;
            // Only a server-generated identifier and a known extension
            // enter the header, even for names containing control characters.
            let ext = if mode == Download::Web {
                "webp"
            } else {
                path.rsplit_once('.')?.1
            };
            let name = format!(
                "attachment; filename=\"photo-{}.{}\"",
                self.photos[&path].id, ext
            );
            Some((selected, name))
        })
        .await
        .ok()??;
        let mut response = selected.respond(request, head);
        if response.status() == StatusCode::OK {
            response
                .headers_mut()
                .insert(header::CONTENT_DISPOSITION, name.parse().ok()?);
        }
        Some(response)
    }

    pub(crate) async fn serve(
        self: std::sync::Arc<Self>,
        path: String,
        query: String,
        request: &HeaderMap,
        head: bool,
    ) -> Option<Response> {
        let selected = tokio::task::spawn_blocking(move || self.select(&path, &query))
            .await
            .ok()??;
        Some(selected.respond(request, head))
    }
}

impl Selected {
    fn respond(self, request: &HeaderMap, head: bool) -> Response {
        let mut response = Resource::photo(self.mime, self.stamp.size, &self.tag, self.cache)
            .respond(request, StatusCode::OK, head);
        if !head && response.status() == StatusCode::OK {
            *response.body_mut() = stream(self.file, self.stamp);
        }
        response
    }
}

impl Photo {
    // Cache-bust both the preload and the image when this generation changes,
    // including a newly available representation on an otherwise unchanged source.
    pub(super) fn revision(&self, path: &str) -> String {
        digest(&serde_json::to_vec(&(path, self)).expect("serializable photo"))
    }
}

// Unlink changes ctime even when the open file's data is untouched. Watch
// this descriptor's inode for writes so a restored mtime followed by unlink
// cannot disguise an in-place edit. Without a watch, keep strict equality.
#[cfg(target_os = "linux")]
fn watch_data(file: &File) -> Option<OwnedFd> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use std::os::fd::AsRawFd;
    let watch = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok()?;
    let path = format!("/proc/self/fd/{}", file.as_raw_fd());
    inotify::add_watch(&watch, path, WatchFlags::MODIFY).ok()?;
    Some(watch)
}

#[cfg(not(target_os = "linux"))]
fn watch_data(_: &File) -> Option<OwnedFd> {
    None
}

const FRAME: u64 = 128 * 1024;

fn stream(file: File, stamp: Stamp) -> Body {
    Body::from_stream(futures_util::stream::try_unfold(
        (file, stamp.size, stamp, None),
        |(mut file, left, mut expected, mut watch)| async move {
            if left == 0 {
                return Ok::<_, io::Error>(None);
            }
            tokio::task::spawn_blocking(move || {
                if left == expected.size && left > FRAME {
                    watch = watch_data(&file);
                    if Stamp::read(&file)? != expected {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                }
                let mut buf = vec![0; usize::try_from(left.min(FRAME)).expect("bounded")];
                file.read_exact(&mut buf)?;
                let metadata = file.metadata()?;
                let current = Stamp::from_metadata(&metadata);
                if current != expected {
                    // Only allow one transition to a detached inode. A queued
                    // change, overflow or read error invalidates the response.
                    if metadata.nlink() != 0
                        || !current.differs_only_in_ctime(expected)
                        || !watch.take().is_some_and(|fd| {
                            rustix::io::read(fd, &mut [0; 64]) == Err(rustix::io::Errno::WOULDBLOCK)
                        })
                    {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    expected = current;
                }
                let remaining = left - buf.len() as u64;
                Ok(Some((buf, (file, remaining, expected, watch))))
            })
            .await?
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_int_then_clamp_then_snap_up() {
        for (query, parsed, rung) in [
            ("", 1600, 1600),
            ("w=0", 1600, 1600),
            ("w=-0", 1600, 1600),
            ("w=abc", 1600, 1600),
            ("w=50", 100, 400),
            ("w=-10", 100, 400),
            ("w=9999", 4000, 4000),
            ("w=400", 400, 400),
            ("w=401", 401, 800),
            ("w=1400", 1400, 1600),
            ("w=2401", 2401, 2401),
            ("w=1200.9&w=42", 1200, 1200),
            ("w=%EF%BB%BF%2B801px", 801, 1200),
            ("w=9999999999999999999", 4000, 4000),
        ] {
            assert_eq!((width(query), snapped(query)), (parsed, rung), "{query}");
        }
    }
}
