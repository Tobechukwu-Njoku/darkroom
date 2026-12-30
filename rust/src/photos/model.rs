//! Keep the Node-compatible content model intact for content-js. Apply the
//! browser's scanFolders merge only to the rendered copy of the model.
use std::collections::{HashMap, HashSet};
use std::io;

use serde_json::{Value, json};

use super::{
    DEFAULT_COLLATOR, DirPhotos, Library, Photos, image_route,
    manifest::{DETAIL, Photo},
    serving::ImageRoute,
};
use crate::{
    appearance::{PhotoText, PhotoTexts},
    config::PhotoOrder,
    content::encode_uri_component,
    representation::Resource,
};

fn clear_render_fields(photo: &mut Value) {
    // Only discovery supplies these rendering fields.
    let fields = photo.as_object_mut().expect("validated photo");
    fields.remove("sources");
    fields.remove("photoId");
    fields.remove("download");
    fields.remove("originalBytes");
    fields.remove("viewerExif");
    fields.remove("viewerDescription");
    // Only an explicit, uniquely matched Studio edit can publish a credit.
    fields.remove("copyright");
    fields.remove("tint");
    fields.remove("namedCover");
    fields.remove("cropStyle");
    fields.remove("contextualAlt");
    fields.remove("localized");
}

// Distribute only known text fields to the published model. Remove any
// same-named internal fields supplied by a custom content.json first.
fn localize<'a>(
    data: &mut Value,
    translations: impl Iterator<Item = (&'a str, &'a Value)>,
    keys: &[&str],
) {
    data.as_object_mut()
        .expect("validated content")
        .remove("localized");
    for (code, fields) in translations {
        for &key in keys {
            if let Some(value) = fields[key].as_str().filter(|s| !s.trim().is_empty()) {
                data["localized"][code][key] = value.into();
            }
        }
    }
}

pub(crate) fn encoded(path: &str) -> String {
    path.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

// Bundled tiles have no file stamp. Use their logical source before
// the template adds an asset version to the URL.
pub(crate) fn photo_id(tile: &Value) -> String {
    tile["photoId"].as_str().map_or_else(
        || {
            let src = tile["src"].as_str().expect("validated photo");
            super::manifest::digest(src.as_bytes())[..32].to_owned()
        },
        str::to_owned,
    )
}

pub(crate) fn local_path(src: &str) -> ImageRoute {
    // Resolve dot segments exactly as the browser does for the root-relative
    // path emitted by the template. Never accept a new scheme or authority.
    let path = src.trim_start_matches('/');
    let route = url::Url::parse(&format!("https://local.invalid/{path}"))
        .map_or(ImageRoute::Rejected, |url| image_route(url.path()));
    // A URL parser normalizes literal backslashes to separators. Classify
    // the route first, but never promote an unsafe input to a usable path.
    match route {
        ImageRoute::Local(_) if super::image_path(src).is_none() => ImageRoute::Rejected,
        _ => route,
    }
}

impl Photos for Library {
    fn gallery_folders(&self) -> Vec<String> {
        self.directories
            .iter()
            .filter(|(folder, entries)| {
                !folder.is_empty()
                    && !folder.contains('/')
                    && entries.iter().any(|(name, _)| {
                        self.photos
                            .get(&format!("{folder}/{name}"))
                            .is_some_and(|photo| self.displayable(name, photo))
                    })
            })
            .map(|(folder, _)| folder.clone())
            .collect()
    }

    fn images_in(&self, folder: &str) -> Vec<String> {
        // Content defaults (in particular the About portrait) use filenames.
        self.ordered_images(folder, PhotoOrder::Filename)
    }
}

impl Library {
    pub(crate) fn has_compatibility_inputs(&self) -> bool {
        self.photos.keys().any(|path| super::needs_webp(path))
    }

    fn ordered_images(&self, folder: &str, order: PhotoOrder) -> Vec<String> {
        let Some(entries) = self.directories.get(folder) else {
            return vec![];
        };
        let mut names: Vec<_> = entries
            .iter()
            .filter_map(|(name, _)| {
                let photo = self.photos.get(&format!("{folder}/{name}"))?;
                (!self.needs_display_copy(name) || self.displayable(name, photo))
                    .then_some((name, photo))
            })
            .collect();
        let locale = DirPhotos::with_locale(&self.root, self.locale.as_deref());
        let collator = locale.collator.as_deref().unwrap_or(&DEFAULT_COLLATOR);
        // Entries start in byte order, so even equivalent numeric names are stable.
        names.sort_by(|(a, left), (b, right)| {
            match order {
                PhotoOrder::Filename => std::cmp::Ordering::Equal,
                PhotoOrder::Newest => right.source.mtime.cmp(&left.source.mtime),
                PhotoOrder::Oldest => left.source.mtime.cmp(&right.source.mtime),
                PhotoOrder::DateTaken => right.date_taken.cmp(&left.date_taken),
            }
            .then_with(|| collator.compare(a, b))
        });
        names.into_iter().map(|(name, _)| name.clone()).collect()
    }

    pub(super) fn needs_display_copy(&self, path: &str) -> bool {
        self.protected() || super::needs_webp(path)
    }

    fn displayable(&self, path: &str, photo: &Photo) -> bool {
        photo.width > 0
            && (!self.needs_display_copy(path)
                || photo
                    .variants
                    .iter()
                    .any(|v| v.w != DETAIL && v.format == "webp"))
    }

    pub(crate) fn listings(
        &self,
        routes: &mut HashMap<String, Resource>,
        previous: Option<(&Self, &HashMap<String, Resource>)>,
    ) -> io::Result<()> {
        // A ladder change cannot affect the listing. Reuse its complete
        // representations only when all inputs to the JSON still match.
        if let Some((old, cache)) = previous
            && self.directories == old.directories
            && self
                .photos
                .iter()
                .map(|(path, p)| (path, p.landscape()))
                .eq(old.photos.iter().map(|(path, p)| (path, p.landscape())))
        {
            routes.extend(
                cache
                    .iter()
                    .filter(|(path, _)| path.starts_with("/images/"))
                    .map(|(path, res)| (path.clone(), res.clone())),
            );
            return Ok(());
        }
        for (folder, entries) in &self.directories {
            let files = entries
                .iter()
                .map(|(name, entry)| {
                    let path = if folder.is_empty() {
                        name.clone()
                    } else {
                        format!("{folder}/{name}")
                    };
                    let landscape = self
                        .photos
                        .get(&path)
                        .is_some_and(super::manifest::Photo::landscape);
                    json!({
                        "name": name,
                        "type": if *entry == super::files::Entry::Directory { "directory" } else { "file" },
                        "isLandscape": landscape,
                    })
                })
                .collect::<Vec<_>>();
            // The script inventory also parses JSON as HTML. Keep filenames data
            // even if someone opens the response with the wrong content type.
            let json = serde_json::to_string(&files)?.replace('<', "\\u003c");
            let path = format!("/images/{}", encoded(folder));
            let listing = Resource::refresh_text(
                previous.and_then(|(_, cache)| cache.get(&path)),
                "application/json",
                "no-store",
                json.into(),
            )?;
            if !folder.is_empty() {
                routes.insert(format!("{path}/"), listing.clone());
            }
            routes.insert(path, listing);
        }
        Ok(())
    }

    pub(crate) fn populate(
        &self,
        model: &mut Value,
        folders: &HashMap<String, String>,
        show_gallery_intros: bool,
        text: &PhotoTexts,
        translations: &Value,
    ) {
        let auto = model["autoScanFolders"] == true;
        let languages = crate::language::Language::available(model)
            .iter()
            .skip(1)
            .filter_map(|l| Some((l.code, translations.get(l.code)?)))
            .collect::<Vec<_>>();
        localize(model, languages.iter().copied(), &["name", "slogan"]);
        localize(
            &mut model["about"],
            languages.iter().map(|&(code, site)| (code, &site["about"])),
            &["bio", "location"],
        );
        for category in model["categories"]
            .as_array_mut()
            .expect("validated categories")
        {
            let id = category["id"].as_str().expect("validated id").to_owned();
            let folder = folders.get(&id).unwrap_or(&id);
            let galleries = languages
                .iter()
                .filter_map(|&(code, site)| Some((code, site["galleries"].get(&id)?)))
                .collect::<Vec<_>>();
            localize(
                category,
                galleries.iter().copied(),
                &["title", "tagline", "description"],
            );
            let has_folder_photo = self.populate_tiles(
                category["photos"].as_array_mut().expect("validated photos"),
                folder,
                auto,
                text.get(&id),
                &galleries,
            );
            let fields = category.as_object_mut().expect("validated category");
            fields.remove("folderIntroduction");
            if show_gallery_intros
                && has_folder_photo
                && !fields.contains_key("description")
                && let Some(text) = self.gallery_introduction(folder)
            {
                fields.insert("folderIntroduction".into(), Value::String(text));
                for (code, gallery) in galleries {
                    if let Some(intro) = gallery["introduction"].as_str() {
                        category["localized"][code]["folderIntroduction"] = intro.into();
                    }
                }
            }
        }
        self.populate_portrait(&mut model["about"]);
    }

    fn populate_tiles<'a>(
        &'a self,
        photos: &mut Vec<Value>,
        folder: &str,
        auto: bool,
        edits: Option<&HashMap<String, PhotoText>>,
        galleries: &[(&str, &Value)],
    ) -> bool {
        // Defer just the matching tiles until we know whether another
        // published photo in this gallery shares the same filename.
        let mut pending = HashMap::new();
        let mut prepare = |index, name: &str, source: &'a Photo, tile: &mut Value, fallback| {
            let edit = edits.and_then(|entries| entries.get(name));
            let variants = galleries
                .iter()
                .filter_map(|&(code, gallery)| Some((code, gallery["photos"].get(name)?)))
                .collect::<Vec<_>>();
            if (edit.is_some() || !variants.is_empty()) && tile["placeholder"] != true {
                pending
                    .entry(name.to_owned())
                    .or_insert_with(Vec::new)
                    .push((index, source, fallback, edit, variants));
            } else {
                source.apply_text(tile, fallback, None, &[]);
            }
        };
        // Local tiles and their preloads require a discovered, ready image
        // even when scanning for additional photos is disabled.
        let mut configured = HashSet::new();
        let mut has_folder_photo = false;
        let mut kept = 0;
        photos.retain_mut(|photo| {
            clear_render_fields(photo);
            match self.version(&mut photo["src"]) {
                ImageRoute::Other => (),
                ImageRoute::Rejected => return false,
                ImageRoute::Local(path) => {
                    let source = &self.photos[&path];
                    source.populate(photo, &path, self.needs_display_copy(&path));
                    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
                    prepare(kept, name, source, photo, filename_alt(name, None));
                    // Keep stand-ins in the deduplication set, but never let
                    // them authorise publishing the folder's introduction.
                    if parent == folder && photo["placeholder"] != true {
                        has_folder_photo = true;
                    }
                    configured.insert(path);
                }
            }
            kept += 1;
            true
        });
        let names = if auto {
            self.ordered_images(folder, self.photo_order)
        } else {
            Vec::new()
        };
        for name in names {
            let path = format!("{folder}/{name}");
            let photo = &self.photos[&path];
            if !self.displayable(&path, photo) || configured.contains(&path) {
                continue;
            }
            let mut tile = json!({
                "src": format!("images/{}?{}", encoded(&path), photo.version_query(&path)),
            });
            photo.populate(&mut tile, &path, self.needs_display_copy(&path));
            let fallback = filename_alt(&name, Some(&mut tile));
            prepare(photos.len(), &name, photo, &mut tile, fallback);
            photos.push(tile);
        }
        for matches in pending.into_values() {
            let unique = matches.len() == 1;
            for (index, source, fallback, edit, variants) in matches {
                let (edit, variants) = if unique {
                    (edit, variants)
                } else {
                    (None, vec![])
                };
                source.apply_text(&mut photos[index], fallback, edit, &variants);
            }
        }
        if photos.len() > kept {
            has_folder_photo = true;
            photos.retain(|photo| photo["placeholder"] != true);
        }
        has_folder_photo
    }

    fn populate_portrait(&self, about: &mut Value) {
        about["sources"] = Value::Null;
        let portrait = self.version(&mut about["photo"]);
        if let ImageRoute::Local(path) = portrait {
            let photo = &self.photos[&path];
            about["sources"] = photo.sources(&path);
            about["w"] = json!(photo.width);
            about["h"] = json!(photo.height);
        } else if portrait == ImageRoute::Rejected
            || about["photo"]
                .as_str()
                .is_some_and(|s| s.trim_start_matches('/').starts_with("images/"))
        {
            about["photo"] = json!(crate::placeholders::PROFILE_TILE);
        }
    }

    fn version(&self, src: &mut Value) -> ImageRoute {
        let Some(url) = src.as_str() else {
            return ImageRoute::Other;
        };
        let route = local_path(url);
        let ImageRoute::Local(path) = &route else {
            return route;
        };
        let Some(photo) = self.photos.get(path).filter(|p| self.displayable(path, p)) else {
            return ImageRoute::Rejected;
        };
        let (url, fragment) = url.split_at(url.find('#').unwrap_or(url.len()));
        let query = &url[url.find('?').unwrap_or(url.len())..];
        let sep = if query.is_empty() { '?' } else { '&' };
        *src = json!(format!(
            "images/{}{query}{sep}{}{fragment}",
            encoded(path),
            photo.version_query(path)
        ));
        route
    }
}

impl Photo {
    fn apply_text(
        &self,
        tile: &mut Value,
        fallback: String,
        edit: Option<&PhotoText>,
        variants: &[(&str, &Value)],
    ) {
        if let Some(edit) = edit {
            edit.apply(tile);
        }
        let show_description =
            self.captions.is_some() || edit.is_some_and(|e| e.description.is_some());
        for &(code, fields) in variants {
            let mut translated = json!({});
            let mut show = show_description;
            for key in ["caption", "description", "alt"] {
                if let Some(value) = fields[key].as_str().filter(|s| !s.trim().is_empty()) {
                    translated[key] = value.into();
                    show |= key == "description";
                } else if let Some(value) = tile.get(key) {
                    translated[key] = value.clone();
                }
            }
            self.resolve_text(&mut translated, fallback.clone(), show);
            tile["localized"][code] = translated;
        }
        self.resolve_text(tile, fallback, show_description);
    }

    fn resolve_text(&self, tile: &mut Value, fallback: String, show_description: bool) {
        // Even an empty authored caption or description suppresses import
        // of that field. Keep the existing alt choice ahead of embedded text.
        let authored = photo_text(tile).map(str::to_owned);
        if let Some(captions) = &self.captions {
            if tile.get("caption").is_none()
                && let Some(title) = &captions.title
            {
                tile["caption"] = json!(title);
            }
            if tile.get("description").is_none()
                && let Some(description) = &captions.description
            {
                tile["description"] = json!(description);
            }
        }
        // An explicit Studio description can stand alone. Never reveal an
        // existing SEO description just because another field was edited.
        if show_description
            && let Some(description) = tile["description"].as_str().map(str::trim)
            && !description.is_empty()
            && tile["caption"].as_str().map(str::trim) != Some(description)
        {
            tile["viewerDescription"] = json!(description);
        }
        if let Some(text) = authored.or_else(|| photo_text(tile).map(str::to_owned)) {
            tile["alt"] = Value::String(text);
        } else if needs_position(&fallback) {
            tile["contextualAlt"] = json!(true);
        } else {
            tile["alt"] = Value::String(fallback);
        }
    }

    fn version_query(&self, path: &str) -> String {
        format!("v={}&photo={}", &self.revision(path)[..32], self.id)
    }

    fn populate(&self, tile: &mut Value, path: &str, copy_only: bool) {
        tile["photoId"] = json!(self.id);
        if std::path::Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case("cover"))
        {
            tile["namedCover"] = json!(true);
        }
        tile["sources"] = self.sources(path);
        let (width, height) = if copy_only {
            // The viewer's existing memory limits apply to the WebP detail,
            // even when the original is far too large to load in a browser.
            let size = self.fit(DETAIL);
            if let Some(detail) = self.variants.iter().rev().find(|v| v.format == "webp")
                && self.fit(detail.w) == size
            {
                tile["originalBytes"] = json!(detail.bytes);
            }
            size
        } else {
            tile["originalBytes"] = json!(self.source.size);
            (self.width, self.height)
        };
        tile["w"] = json!(width);
        tile["h"] = json!(height);
        if let Some(tint) = self.variants.iter().find_map(|v| v.tint) {
            tile["tint"] = json!(tint);
        }
        if let Some(settings) = &self.viewer_exif
            && !settings.is_empty()
        {
            tile["viewerExif"] = json!(settings);
        }
    }

    fn sources(&self, path: &str) -> Value {
        let mut sources = Vec::new();
        let widest = self
            .variants
            .iter()
            .filter(|v| v.w != DETAIL && v.format != "jxl")
            .map(|v| self.fit(v.w).0)
            .max()
            .unwrap_or(0);
        let url = format!("/images/{}", encoded(path));
        let variant_url = |v: &super::manifest::Variant| {
            format!(
                "{url}?w={}&format={}&hash={}&photo={}",
                v.w, v.format, v.hash, self.id
            )
        };
        for format in ["jxl", "avif", "webp"] {
            let mut candidates = Vec::new();
            let mut last = 0;
            let mut detail = String::new();
            for v in self
                .variants
                .iter()
                .filter(|v| v.w != DETAIL && v.format == format)
            {
                // Portrait rungs can have identical pixel widths. HTML
                // descriptors name real pixels and must be unique.
                let width = self.fit(v.w).0;
                if width > last {
                    detail = variant_url(v);
                    candidates.push(format!("{detail} {width}w"));
                    last = width;
                }
            }
            // Picture selects a format before considering any widths. A
            // partial set must not mask larger candidates. Only advertise
            // JPEG XL alongside a responsive WebP fallback.
            if last == 0
                || (format != "webp" && last < widest)
                || (format == "jxl"
                    && !self
                        .variants
                        .iter()
                        .any(|v| v.w != DETAIL && v.format == "webp"))
            {
                continue;
            }
            // For a source inside the largest box, the last step is the
            // original itself. A larger source still observes the height cap.
            if !self.requires_copy(path)
                && last < self.width
                && self.fit(2400) == (self.width, self.height)
            {
                if format == "jxl" {
                    continue;
                }
                detail = format!("{url}?original&{}", self.version_query(path));
                candidates.push(format!("{detail} {}w", self.width));
            }
            // Only encoded paths and verified hashes reach the viewer's CSS.
            let mut source = json!({
                "type":format!("image/{format}"), "srcset":candidates.join(", "), "detail":detail
            });
            // The last responsive candidate is also the script-free detail.
            // Only the fallback/zoom URL may use the separate larger WebP.
            if format == "webp" && super::needs_webp(path) {
                let best = self
                    .variants
                    .iter()
                    .rev()
                    .find(|v| v.format == "webp")
                    .expect("at least one responsive WebP");
                source["fallback"] = json!(variant_url(best));
            }
            sources.push(source);
        }
        Value::Array(sources)
    }
}

// Only the final list accounts for unavailable files, curated positions
// and the removal of stand-ins.
pub(crate) fn label_positions(category: &mut Value, languages: &[crate::language::Language]) {
    let titles: Vec<_> = languages
        .iter()
        .map(|lang| (lang, lang.text(category, "title").trim().to_owned()))
        .collect();
    let photos = category["photos"].as_array_mut().expect("validated photos");
    let count = photos.len();
    for (index, photo) in photos.iter_mut().enumerate() {
        for (lang, title) in &titles {
            if lang.photo_text(photo)["contextualAlt"] == true {
                let content = if lang.code == "en" {
                    &mut *photo
                } else {
                    &mut photo["localized"][lang.code]
                };
                content["contextualAlt"] = true.into();
                content["alt"] = lang.photo_position(index + 1, count, title).into();
            }
        }
    }
}

pub(crate) fn photo_text(photo: &Value) -> Option<&str> {
    ["alt", "description", "caption"]
        .into_iter()
        .filter_map(|key| photo[key].as_str())
        .find(|s| !s.trim().is_empty())
}

fn needs_position(subject: &str) -> bool {
    !subject.chars().any(char::is_alphanumeric) || camera_name(subject)
}

pub(crate) fn has_subject(name: &str) -> bool {
    !needs_position(&filename_alt(name, None))
}

// Match a complete camera counter with optional numeric export suffixes.
// A subject before or after the counter is still useful to the reader.
fn camera_name(subject: &str) -> bool {
    let lower = subject.to_ascii_lowercase();
    ["dscf", "dscn", "dsc", "img"].iter().any(|prefix| {
        let Some(rest) = lower.strip_prefix(prefix) else {
            return false;
        };
        let mut parts = rest.split([' ', '.']).filter(|s| !s.is_empty());
        parts
            .next()
            .is_some_and(|s| s.len() >= 4 && s.bytes().all(|b| b.is_ascii_digit()))
            && parts.all(|s| s.bytes().all(|b| b.is_ascii_digit()))
    })
}

// Strip flags for both kinds of photo. Only auto-discovered tiles inherit
// layout flags from the filename, curated layouts remain editor-controlled.
fn filename_alt(name: &str, mut tile: Option<&mut Value>) -> String {
    let mut rest = name.rsplit_once('.').map_or(name, |(base, _)| base);
    let mut alt = String::new();
    while let Some((prefix, suffix)) = rest.split_once("--") {
        alt.push_str(prefix);
        let end = suffix.bytes().take_while(u8::is_ascii_alphabetic).count();
        if end == 0 {
            alt.push('-');
            rest = &rest[prefix.len() + 1..];
        } else {
            let flag = suffix[..end].to_ascii_lowercase();
            if let Some(tile) = &mut tile
                && matches!(flag.as_str(), "full" | "isolate" | "feature")
            {
                tile[flag] = json!(true);
            }
            rest = &suffix[end..];
        }
    }
    alt.push_str(rest);
    let words = alt
        .split(|c: char| matches!(c, '-' | '_') || c.is_whitespace() || c.is_control())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let subject = words
        .split_once(' ')
        .map_or(words.as_str(), |(first, rest)| {
            if first.bytes().all(|b| b.is_ascii_digit()) {
                rest
            } else {
                &words
            }
        });
    let mut chars = subject.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    first.to_uppercase().chain(chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_browser_paths_without_decoding_separators_or_accepting_schemes() {
        for src in [
            "./images/film/1%20me.jpg?w=400#view",
            "./%69mages/film/1%20me.jpg?w=400#view",
            "/./images/film/1 me.jpg",
            "images/film/./1%20me.jpg",
            "images/other/../film/1%20me.jpg",
            "./%2e/images/film/1%20me.jpg",
        ] {
            assert_eq!(
                local_path(src).into_path().as_deref(),
                Some("film/1 me.jpg"),
                "{src}"
            );
        }
        for src in [
            "https://outside.invalid/images/1.jpg",
            "//outside.invalid/images/1.jpg",
            "./%2569mages/film/1.jpg",
            "./images%252Ffilm/1.jpg",
            "./images-old%2Ffilm/1.jpg",
            "./assets%2Fimages/1.jpg",
            "./images/%2e%2e/server.js",
            "assets/placeholders/tile-3.svg",
        ] {
            assert_eq!(local_path(src), ImageRoute::Other, "{src}");
        }
        for src in [
            "./images%2Ffilm/1.jpg",
            "./%69mages%2ffilm/1.jpg",
            "./images%5Cfilm/1.jpg",
            "./%69mages%5cfilm/1.jpg",
            "./images%2F%FF/1.jpg",
            "./images/film%2F1.jpg",
            "./images/film%5C1.jpg",
            "./images/.private/1.jpg",
            "./%69mages/film/%2edraft.jpg",
        ] {
            assert_eq!(local_path(src), ImageRoute::Rejected, "{src}");
        }
    }

    #[test]
    fn curated_local_photos_require_a_ready_file_and_recover_editor_fields() -> io::Result<()> {
        use std::fs;
        let root = tempfile::tempdir()?;
        let (cfg, _) = crate::startup_at(&crate::jsenv::Env::empty(), root.path()).expect("config");
        let dir = cfg.photos_dir.join("film");
        fs::create_dir_all(&dir)?;
        let path = dir.join("hero.jpg");
        let jpeg = include_bytes!("../../tests/fixtures/wide.jpeg");
        let check = |ready: bool| -> io::Result<()> {
            let library = Library::scan(&cfg, None, None)?;
            for auto in [true, false] {
                let source = json!({
                    "autoScanFolders":auto,"about":{"photo":""},
                    "categories":[{"id":"film","photos":[
                        {"src":"./%69mages/film/hero.jpg","caption":"Custom","full":true,"feature":true,"isolate":true},
                        {"src":"assets/placeholders/tile-3.svg","placeholder":true}
                    ]}]
                });
                let mut rendered = source.clone();
                library.populate(
                    &mut rendered,
                    &HashMap::new(),
                    false,
                    &PhotoTexts::new(),
                    &Value::Null,
                );
                let photos = rendered["categories"][0]["photos"]
                    .as_array()
                    .expect("photos");
                assert_eq!(
                    photos.len(),
                    usize::from(ready) + 1,
                    "withhold missing, empty and directory sources before rendering"
                );
                assert_eq!(photos.last(), Some(&source["categories"][0]["photos"][1]));
                if ready {
                    assert!(
                        photos[0]["src"]
                            .as_str()
                            .expect("version")
                            .starts_with("images/film/hero.jpg?v=")
                    );
                    assert_eq!(photos[0]["caption"], "Custom");
                    for flag in ["full", "feature", "isolate"] {
                        assert_eq!(photos[0][flag], true);
                    }
                }
            }
            Ok(())
        };
        fs::write(&path, jpeg)?;
        check(true)?;
        fs::remove_file(&path)?;
        check(false)?;
        fs::create_dir(&path)?;
        check(false)?;
        fs::remove_dir(&path)?;
        let mut open = fs::File::create(&path)?;
        check(false)?;
        io::Write::write_all(&mut open, jpeg)?;
        drop(open);
        check(true)
    }

    #[test]
    fn curated_geometry_keeps_editorial_fields() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let (cfg, _) = crate::startup_at(&crate::jsenv::Env::empty(), root.path()).expect("config");
        std::fs::create_dir_all(cfg.photos_dir.join("film"))?;
        std::fs::write(
            cfg.photos_dir.join("film/1.webp"),
            include_bytes!("../../tests/fixtures/rotated.webp"),
        )?;
        let library = Library::scan(&cfg, None, None)?;
        let mut model = json!({
            "autoScanFolders":false, "about":{"photo":""},
            "categories":[{"id":"film","photos":[{
                "src":"images/film/1.webp","w":32,"h":16,"caption":"Custom",
                "full":true,"feature":true,"isolate":true,"originalBytes":1
            }]}]
        });
        library.populate(
            &mut model,
            &HashMap::new(),
            false,
            &PhotoTexts::new(),
            &Value::Null,
        );
        let photo = &model["categories"][0]["photos"][0];
        assert_eq!(photo["w"], 16);
        assert_eq!(photo["h"], 32);
        assert_eq!(
            photo["originalBytes"],
            include_bytes!("../../tests/fixtures/rotated.webp").len()
        );
        assert_eq!(photo["caption"], "Custom");
        for flag in ["full", "feature", "isolate"] {
            assert_eq!(photo[flag], true);
        }
        Ok(())
    }

    #[test]
    fn filename_alt_omits_order_and_flags_but_keeps_subject_and_case() {
        let mut tile = json!({});
        let alt = filename_alt(
            "03_blue-sky--FULL--feature--isolate--unknown.jpg",
            Some(&mut tile),
        );
        assert_eq!(alt, "Blue sky");
        assert_eq!(tile, json!({"full":true,"feature":true,"isolate":true}));
        let mut tile = json!({});
        let alt = filename_alt("hill--fuller--featured--isolate2.JPG", Some(&mut tile));
        assert_eq!(alt, "Hill2");
        assert_eq!(tile, json!({"isolate":true}));
        for (file, expected) in [
            ("01-red-fox-in-winter.jpg", "Red fox in winter"),
            ("2_été  à_Paris--full.JPG", "Été à Paris"),
            ("5th-avenue.jpg", "5th avenue"),
            ("02-st. John's, dawn.jpg", "St. John's, dawn"),
            ("42.png", "42"),
            ("---.jpg", ""),
        ] {
            assert_eq!(filename_alt(file, None), expected);
        }
    }

    #[test]
    fn only_plain_camera_counters_lose_their_filename_label() {
        for file in [
            "DSC00477.jpg",
            "_DSC7168-2.jpg",
            "01-IMG_1234--full.jpg",
            "dscf.1234.JPG",
        ] {
            assert!(camera_name(&filename_alt(file, None)), "{file}");
        }
        for file in [
            "IMG_1234-sunrise.jpg",
            "DSCovers.jpg",
            "IMG_7.jpg",
            "St. John's, dawn.jpg",
            "42.jpg",
        ] {
            assert!(!camera_name(&filename_alt(file, None)), "{file}");
        }
    }
}

#[cfg(test)]
mod responsive_tests {
    use super::super::{
        files::Stamp,
        manifest::{LADDER, Photo, Variant},
    };
    use std::io;

    fn ladder(width: u32, webp: u32, avif: u32) -> io::Result<Photo> {
        let mut photo = Photo {
            copy_id: None,
            colour: crate::photos::colour::Colour::Normal,
            source: Stamp::read(&tempfile::tempfile()?)?,
            id: "ab".repeat(16),
            width,
            height: 124,
            orientation: 1,
            viewer_exif: None,
            date_taken: None,
            captions: None,
            variants: vec![],
            download: None,
        };
        for w in LADDER {
            for (format, max) in [("webp", webp), ("avif", avif)] {
                if w <= max {
                    photo.variants.push(Variant {
                        w,
                        format: format.into(),
                        file: String::new(),
                        hash: "ab".repeat(32),
                        bytes: 1,
                        stamp: Some(photo.source),
                        tint: None,
                    });
                }
            }
        }
        Ok(photo)
    }

    #[test]
    fn jxl_needs_a_webp_fallback_and_must_reach_the_largest_candidate() -> io::Result<()> {
        let mut photo = ladder(900, 800, 800)?;
        let mut copy = photo.variants[0].clone();
        copy.format = "jxl".into();
        for width in [400, 800] {
            copy.w = width;
            photo.variants.push(copy.clone());
            let sources = photo.sources("photo.png");
            assert_eq!(sources[0]["type"], "image/avif");
            assert_eq!(sources[1]["type"], "image/webp");
        }
        copy.w = 1200;
        photo.variants.push(copy);
        let sources = photo.sources("photo.png");
        assert_eq!(sources[0]["type"], "image/jxl");
        assert_eq!(sources[1]["type"], "image/avif");
        assert_eq!(sources[2]["type"], "image/webp");
        photo.variants.retain(|v| v.format == "jxl");
        assert_eq!(photo.sources("photo.png"), serde_json::json!([]));
        Ok(())
    }

    #[test]
    fn partial_avif_cannot_displace_a_larger_webp() -> io::Result<()> {
        for avif in [0, 400, 800, 1200] {
            let sources = ladder(2450, 1200, avif)?.sources("photo.png");
            let primary = &sources[0];
            let format = if avif == 1200 { "avif" } else { "webp" };
            assert_eq!(primary["type"], format!("image/{format}"));
            assert!(primary["srcset"].as_str().expect("set").ends_with(" 1200w"));
        }
        Ok(())
    }

    #[test]
    fn viewer_keeps_the_largest_available_detail() -> io::Result<()> {
        for (width, last, expected) in [
            (799, 400, "?original"),
            (1000, 800, "?original"),
            (2450, 2000, "?w=2000&format=avif"),
            (2450, 2400, "?w=2400&format=avif"),
        ] {
            let sources = ladder(width, last, last)?.sources("photo.png");
            assert!(
                sources[0]["detail"]
                    .as_str()
                    .expect("detail")
                    .contains(expected),
                "{width} {last}"
            );
        }
        Ok(())
    }
}
