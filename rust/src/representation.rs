//! Build the wire representations once. Negotiation only borrows request fields and clones Bytes.
use std::io::{self, Write};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
struct Variant {
    bytes: Bytes,
    tag: HeaderValue,
    length: HeaderValue,
    encoding: Option<&'static str>,
}

impl Variant {
    fn streamed(size: u64, tag: &str) -> Self {
        Self {
            bytes: Bytes::new(),
            tag: format!("\"{tag}\"").parse().expect("hex tag"),
            length: HeaderValue::from(size),
            encoding: None,
        }
    }

    fn new(bytes: Bytes, encoding: Option<&'static str>) -> Self {
        // Hash the actual wire bytes so even an encoder upgrade invalidates stale validators.
        let suffix = match encoding {
            Some("br") => "-br",
            Some(_) => "-gz",
            None => "",
        };
        let tag = format!(
            "\"{:x}{suffix}\"",
            Bytes::copy_from_slice(&Sha256::digest(&bytes))
        )
        .parse()
        .expect("quoted hex");
        Self {
            length: HeaderValue::from(bytes.len()),
            bytes,
            tag,
            encoding,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Resource {
    mime: &'static str,
    pub(crate) cache: &'static str,
    pub(crate) csp: Option<&'static HeaderValue>,
    identity: Variant,
    compressed: Option<[Variant; 2]>,
    chunks: Option<Box<[Bytes; 5]>>,
}

impl Resource {
    pub(crate) fn html(&self) -> &str {
        std::str::from_utf8(&self.identity.bytes).expect("rendered HTML")
    }

    // Stream slices of one gallery. Only the metadata and the position of
    // autofocus vary per photo. The strong validator covers both edits and
    // the original wire bytes without rehashing the whole gallery per link.
    pub(crate) fn with_preview(
        &self,
        replace: std::ops::Range<usize>,
        tags: Bytes,
        focus: usize,
    ) -> Self {
        let gallery = &self.identity.bytes;
        let autofocus = Bytes::from_static(b" autofocus");
        let mut hash = Sha256::new();
        hash.update(self.identity.tag.as_bytes());
        for offset in [replace.start, replace.end, focus] {
            hash.update(offset.to_be_bytes());
        }
        hash.update(&autofocus);
        hash.update(&tags);
        let tag = format!("{:x}", Bytes::copy_from_slice(&hash.finalize()));
        let chunks = [
            gallery.slice(..replace.start),
            tags,
            gallery.slice(replace.end..focus),
            autofocus,
            gallery.slice(focus..),
        ];
        let size = chunks.iter().map(|part| part.len() as u64).sum();
        Self {
            identity: Variant::streamed(size, &tag),
            compressed: None,
            chunks: Some(Box::new(chunks)),
            ..self.clone()
        }
    }

    // Compression dominates refresh time. Reuse all three representations
    // together only when their complete identity input and headers match.
    pub(crate) fn refresh_text(
        previous: Option<&Self>,
        mime: &'static str,
        cache: &'static str,
        bytes: Bytes,
    ) -> io::Result<Self> {
        if let Some(old) = previous
            && old.mime == mime
            && old.cache == cache
            && old.identity.bytes == bytes
        {
            return Ok(old.clone());
        }
        // Initial resources use maximum compression. Recompressing a large
        // gallery at that setting can cost most of the publication interval.
        // Build all encodings before swapping, with the same wire-byte ETags.
        if previous.is_some() {
            Self::compress(mime, cache, bytes, 5)
        } else {
            Self::text(mime, cache, bytes)
        }
    }

    pub(crate) fn photo(mime: &'static str, size: u64, tag: &str, cache: &'static str) -> Self {
        Self {
            mime,
            cache,
            csp: None,
            compressed: None,
            chunks: None,
            identity: Variant::streamed(size, tag),
        }
    }
    pub(crate) fn binary(mime: &'static str, cache: &'static str, bytes: Bytes) -> Self {
        Self {
            mime,
            cache,
            csp: None,
            identity: Variant::new(bytes, None),
            compressed: None,
            chunks: None,
        }
    }

    pub(crate) fn text(mime: &'static str, cache: &'static str, bytes: Bytes) -> io::Result<Self> {
        Self::compress(mime, cache, bytes, 11)
    }

    fn compress(
        mime: &'static str,
        cache: &'static str,
        bytes: Bytes,
        quality: i32,
    ) -> io::Result<Self> {
        let mut br = Vec::new();
        let params = brotli::enc::BrotliEncoderParams {
            quality,
            ..Default::default()
        };
        brotli::BrotliCompress(&mut bytes.as_ref(), &mut br, &params)?;
        let mut gzip = GzEncoder::new(Vec::new(), Compression::best());
        gzip.write_all(&bytes)?;
        Ok(Self {
            compressed: Some([
                Variant::new(br.into(), Some("br")),
                Variant::new(gzip.finish()?.into(), Some("gzip")),
            ]),
            ..Self::binary(mime, cache, bytes)
        })
    }

    pub(crate) fn is_text(&self) -> bool {
        // Fail closed when adding a resource, even if it was accidentally left uncompressed.
        !matches!(self.mime, "image/png" | "font/woff2")
    }

    fn select(&self, request: &HeaderMap) -> Option<&Variant> {
        let mut br = None;
        let mut gzip = None;
        let mut star = None;
        let mut identity = None;
        for field in request.get_all(header::ACCEPT_ENCODING) {
            let Ok(value) = field.to_str() else { continue };
            for item in value.split(',') {
                let (coding, weight) = item.split_once(';').map_or((item, 1000), |(coding, q)| {
                    (coding, quality(q).unwrap_or(0))
                });
                let coding = coding.trim();
                let slot = if coding.eq_ignore_ascii_case("br") {
                    &mut br
                } else if coding.eq_ignore_ascii_case("gzip")
                    || coding.eq_ignore_ascii_case("x-gzip")
                {
                    &mut gzip
                } else if coding.eq_ignore_ascii_case("identity") {
                    &mut identity
                } else if coding == "*" {
                    &mut star
                } else {
                    continue;
                };
                // A repeated coding must not undo an explicit exclusion.
                *slot = Some(slot.map_or(weight, |q: u16| q.min(weight)));
            }
        }
        // Identity is the fallback unless explicitly weighted or forbidden (RFC 9110 §12.5.3).
        if let Some([brotli, gz]) = &self.compressed {
            let b = br.or(star).unwrap_or(0);
            let g = gzip.or(star).unwrap_or(0);
            if b.max(g) > 0 && b.max(g) >= identity.unwrap_or(0) {
                return Some(if b >= g { brotli } else { gz });
            }
        }
        (identity.unwrap_or(u16::from(star != Some(0))) > 0).then_some(&self.identity)
    }

    pub(crate) fn respond(&self, request: &HeaderMap, status: StatusCode, head: bool) -> Response {
        let Some(variant) = self.select(request) else {
            return (
                StatusCode::NOT_ACCEPTABLE,
                [(header::VARY, "Accept-Encoding")],
            )
                .into_response();
        };
        // Preconditions only apply to otherwise successful GET/HEAD requests, in RFC 9110
        // §13.2.2 order. A failed If-Match takes precedence over a possible 304.
        if status == StatusCode::OK
            && request.contains_key(header::IF_MATCH)
            && !matches_tag(request, header::IF_MATCH, &variant.tag)
        {
            return (
                StatusCode::PRECONDITION_FAILED,
                [
                    (header::VARY, "Accept-Encoding"),
                    (header::CACHE_CONTROL, "no-store"),
                    (header::CONTENT_LENGTH, "0"),
                ],
            )
                .into_response();
        }
        let unchanged =
            status == StatusCode::OK && matches_tag(request, header::IF_NONE_MATCH, &variant.tag);
        let mut response = Response::new(if unchanged || head {
            Body::empty()
        } else if let Some(chunks) = &self.chunks {
            Body::from_stream(futures_util::stream::iter(
                (**chunks).clone().into_iter().map(Ok::<_, io::Error>),
            ))
        } else {
            Body::from(variant.bytes.clone())
        });
        *response.status_mut() = if unchanged {
            StatusCode::NOT_MODIFIED
        } else {
            status
        };
        let headers = response.headers_mut();
        headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(self.cache));
        if status == StatusCode::OK
            && let Some(csp) = self.csp
        {
            headers.insert(header::CONTENT_SECURITY_POLICY, csp.clone());
        }
        headers.insert(header::ETAG, variant.tag.clone());
        // A 304 may only advertise the full selected length. Otherwise axum inserts zero.
        headers.insert(header::CONTENT_LENGTH, variant.length.clone());
        if !unchanged {
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(self.mime));
            if let Some(encoding) = variant.encoding {
                headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
            }
        }
        response
    }
}

// Parse qvalues as thousandths, refusing non-HTTP float syntax and extra parameters.
fn quality(parameter: &str) -> Option<u16> {
    let (key, value) = parameter.split_once('=')?;
    if !key.trim().eq_ignore_ascii_case("q") {
        return None;
    }
    let value = value.trim();
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match whole {
        "1" if fraction.bytes().all(|b| b == b'0') => Some(1000),
        "0" => Some(
            fraction
                .bytes()
                .zip([100, 10, 1])
                .map(|(b, scale)| u16::from(b - b'0') * scale)
                .sum(),
        ),
        _ => None,
    }
}

// All our validators are strong. Only If-None-Match permits a weak candidate.
// Commas inside an opaque tag are data, including inside a skipped weak tag.
fn matches_tag(headers: &HeaderMap, field: HeaderName, tag: &HeaderValue) -> bool {
    let allow_weak = field == header::IF_NONE_MATCH;
    headers.get_all(field).iter().any(|value| {
        let mut list = value.as_bytes().trim_ascii();
        if list == b"*" {
            return true;
        }
        while !list.is_empty() {
            if let Some(next) = list.strip_prefix(b",") {
                list = next.trim_ascii_start();
                continue;
            }
            let weak = list.strip_prefix(b"W/");
            let candidate = weak.unwrap_or(list);
            let Some(opaque) = candidate.strip_prefix(b"\"") else {
                break;
            };
            let Some(end) = opaque.iter().position(|&b| b == b'"') else {
                break;
            };
            list = opaque[end + 1..].trim_ascii_start();
            if !list.is_empty() && !list.starts_with(b",") {
                break;
            }
            if (allow_weak || weak.is_none()) && &candidate[..end + 2] == tag.as_bytes() {
                return true;
            }
        }
        false
    })
}
