//! All successful static routes, including aliases, live in one immutable snapshot.
use std::{
    collections::HashMap,
    io,
    sync::{Arc, LazyLock},
};

use arc_swap::ArcSwap;
use axum::{
    body::Bytes,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::Response,
};
use sha2::{Digest, Sha256};

use crate::{
    Config, Content, HEALTHZ_BODY,
    appearance::Appearance,
    config::PublicUrl,
    content, favicon,
    language::{ENGLISH, Language},
    photos::{self, Library},
    placeholders,
    representation::Resource,
    templates::{PhotoIndex, PublishedPhoto, Site},
};

const DAY: &str = "public, max-age=86400";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const HTML: &str = "text/html; charset=utf-8";
const XML: &str = "application/xml; charset=utf-8";
const PLAIN: &str = "text/plain; charset=utf-8";

pub(crate) fn asset_path(name: &str, ext: &str, data: &[u8]) -> String {
    let hash = format!("{:x}", Bytes::copy_from_slice(&Sha256::digest(data)));
    format!("/assets/{name}.{}.{ext}", &hash[..32])
}

pub(crate) fn tile_path(tile: &placeholders::Tile) -> String {
    let name = tile
        .path
        .trim_start_matches("assets/placeholders/")
        .trim_end_matches(".svg");
    asset_path(name, "svg", tile.bytes)
}

#[derive(Debug)]
struct Pages {
    photos: Arc<Library>,
    published: PhotoIndex,
    model: serde_json::Value,
    public_url: PublicUrl,
    appearance: Appearance,
    year: i32,
    icon: Bytes,
    routes: HashMap<String, Resource>,
    missing: Resource,
    wrong_method: Resource,
}

impl Pages {
    fn share_routes(
        site: &Site<'_>,
        gallery: &Resource,
        photos: &PhotoIndex,
        routes: &mut HashMap<String, Resource>,
    ) {
        // Maud escapes all editorial text. These literal tags can only
        // come from the template. Locate all shot boundaries in one pass.
        let html = gallery.html();
        let start = html
            .find(r#"<link rel="canonical""#)
            .expect("canonical link");
        let end = html.find(r#"<meta name="theme-color""#).expect("theme");
        let shots: Vec<_> = html
            .match_indices(r#"<div class="shot""#)
            .map(|(at, tag)| at + tag.len())
            .collect();
        for (key, photo) in photos {
            let path = site.lang.url(&format!("/photo/{key}"));
            if let Some(tags) = site.photo_preview(photo, &path) {
                let page =
                    gallery.with_preview(start..end, tags.into_string().into(), shots[photo.index]);
                routes.insert(path, page);
            }
        }
    }

    // Discovery can lag behind a rename or overwrite. Check the same open
    // descriptor and stamp as the viewer, using only this snapshot's path.
    async fn enquiry_photo(&self, key: &str) -> Option<(&String, &PublishedPhoto)> {
        let entry = self.published.get_key_value(key)?;
        let file = &entry.1.file;
        if placeholders::by_path(file).is_some() {
            return Some(entry);
        }
        let path = photos::image_route(&format!("/{file}")).into_path()?;
        let library = self.photos.clone();
        tokio::task::spawn_blocking(move || library.source_is_current(&path))
            .await
            .ok()?
            .then_some(entry)
    }

    fn render_html(
        site: &Site<'_>,
        previous: Option<&Self>,
        routes: &mut HashMap<String, Resource>,
        published: &mut PhotoIndex,
    ) -> io::Result<()> {
        let page = |path: &str, html: maud::Html| {
            let cached = previous.and_then(|old| old.routes.get(path));
            Resource::refresh_text(cached, HTML, "no-cache", html.into_string().into())
        };
        let lang = site.lang;
        for (index, category) in site.galleries.iter().enumerate() {
            let id = category["id"].as_str().expect("validated gallery");
            let path = lang.url(id);
            let mut entries = PhotoIndex::new();
            let mut resource = page(&path, site.gallery(index, category, &mut entries))?;
            resource.csp = crate::templates::has_viewer(category).then_some(&GALLERY_CSP);
            if site.public_url.configured() {
                Self::share_routes(site, &resource, &entries, routes);
            }
            // Mail and enquiry validation share one language-independent index.
            if lang.code == ENGLISH.code {
                published.extend(entries);
            }
            if index == 0 {
                let home = if site.covers_home {
                    page(&lang.url("/"), site.home())?
                } else {
                    resource.clone()
                };
                routes.insert(lang.url("/index.html"), home.clone());
                routes.insert(lang.url("/"), home);
            }
            routes.insert(path, resource);
        }
        for (path, html) in [
            ("/about", site.about()),
            ("/contact", site.contact()),
            ("/thanks", site.thanks()),
            ("/sitemap", site.sitemap()),
        ] {
            let path = lang.url(path);
            routes.insert(path.clone(), page(&path, html)?);
        }
        Ok(())
    }

    fn render(
        content: Content,
        appearance: Appearance,
        year: i32,
        icon: Bytes,
        photos: Library,
        public_url: PublicUrl,
        previous: Option<&Self>,
    ) -> io::Result<Self> {
        let mut routes = HashMap::new();
        let cached = |path: &str| previous.and_then(|old| old.routes.get(path));
        let old_listings = previous.map(|old| (old.photos.as_ref(), &old.routes));
        photos.listings(&mut routes, old_listings)?;
        let mut published = PhotoIndex::new();
        let site = || Site::new(&content.model, year, &public_url, &appearance);
        for language in Language::available(&content.model) {
            let localized = site().in_language(language);
            Self::render_html(&localized, previous, &mut routes, &mut published)?;
        }
        if public_url.configured() {
            let robots = format!("Sitemap: {}\n", public_url.path("sitemap.xml"));
            for (path, mime, body) in [
                ("/sitemap.xml", XML, site().sitemap_xml()),
                ("/robots.txt", PLAIN, robots),
            ] {
                routes.insert(
                    path.into(),
                    Resource::refresh_text(cached(path), mime, "no-cache", body.into())?,
                );
            }
        }
        routes.insert(
            "/healthz".into(),
            Resource::text(PLAIN, "no-store", HEALTHZ_BODY.into())?,
        );
        for path in ["/favicon.ico", "/favicon.png"] {
            routes.insert(
                path.into(),
                Resource::binary("image/png", DAY, icon.clone()),
            );
        }
        if let Some(logo) = &appearance.logo {
            routes.insert(
                logo.path.clone(),
                Resource::binary("image/png", IMMUTABLE, logo.bytes.clone()),
            );
        }
        for font in appearance.typography().fonts() {
            routes.insert(
                font.path().into(),
                Resource::binary("font/woff2", IMMUTABLE, Bytes::from_static(font.bytes)),
            );
            routes.insert(
                font.licence_path.into(),
                Resource::refresh_text(cached(font.licence_path), PLAIN, DAY, font.licence.into())?,
            );
        }
        for tile in placeholders::TILES {
            let path = tile_path(tile);
            let mut resource = Resource::refresh_text(
                cached(&path),
                placeholders::CONTENT_TYPE,
                IMMUTABLE,
                Bytes::from_static(tile.bytes),
            )?;
            routes.insert(path, resource.clone());
            resource.cache = DAY;
            routes.insert(format!("/{}", tile.path), resource);
        }
        Ok(Self {
            photos: Arc::new(photos),
            published,
            model: content.model,
            public_url,
            appearance,
            year,
            icon,
            routes,
            missing: Resource::text(PLAIN, "no-store", "Not Found".into())?,
            wrong_method: Resource::text(PLAIN, "no-store", "Method Not Allowed".into())?,
        })
    }
}

/// Readers always see one complete generation, even during off-thread recompression.
#[derive(Debug, Clone)]
pub struct AppState {
    pages: Arc<ArcSwap<Pages>>,
    icons: Arc<favicon::Loader>,
    pub(crate) contact: Arc<crate::contact::Contact>,
    hsts: bool,
}

// Notify errors can include configured paths in both their path list and message.
fn watch_error_kind(error: &notify::Error) -> io::ErrorKind {
    match &error.kind {
        notify::ErrorKind::Io(source) => source.kind(),
        notify::ErrorKind::PathNotFound => io::ErrorKind::NotFound,
        _ => io::ErrorKind::Other,
    }
}

impl AppState {
    /// Early Hints use the same startup preset as every page generation.
    pub fn hint_listener(&self, listener: tokio::net::TcpListener) -> crate::hints::HintListener {
        crate::hints::HintListener::new(listener, self.pages.load().appearance.typography())
    }

    /// # Errors
    /// Returns an error if discovery or pre-compression failed. A bad icon only emits a warning.
    pub fn new(cfg: &Config, content: Content, year: i32) -> io::Result<Self> {
        Self::prepare(content, year, Some(cfg))
    }

    pub(crate) fn prepare(
        mut content: Content,
        year: i32,
        cfg: Option<&Config>,
    ) -> io::Result<Self> {
        let icons = Arc::new(favicon::Loader::default());
        let mut icon = Bytes::from_static(favicon::BUNDLED);
        let mut photos = Library::default();
        if let Some(cfg) = cfg {
            photos = Library::scan(cfg, None, None)?;
            content = Self::render_content(cfg, &cfg.appearance, &mut photos, Some(content))?;
            icon = icons.load(&cfg.config_dir.join("favicon.png"), &icon);
        }
        Ok(Self {
            icons,
            pages: Arc::new(ArcSwap::from_pointee(Pages::render(
                content,
                cfg.map_or_default(|cfg| cfg.appearance.clone()),
                year,
                icon,
                photos,
                cfg.map_or_default(|cfg| cfg.public_url.clone()),
                None,
            )?)),
            contact: Arc::new(crate::contact::Contact::new(cfg)),
            hsts: cfg.is_some_and(|cfg| cfg.http.hsts_enabled),
        })
    }

    pub(crate) async fn published_photos(&self, keys: &[String]) -> Option<Vec<PublishedPhoto>> {
        let pages = self.pages.load_full();
        let mut photos = Vec::with_capacity(keys.len());
        for key in keys {
            let (_, photo) = pages.enquiry_photo(key).await?;
            photos.push(photo.clone());
        }
        Some(photos)
    }

    pub(crate) async fn contact_form(
        &self,
        lang: &'static Language,
        fields: &crate::contact::Fields,
        invalid: [bool; 3],
        message: Option<&str>,
    ) -> String {
        let pages = self.pages.load_full();
        let mut photos = Vec::new();
        for key in fields.selection.keys() {
            if let Some(entry) = pages.enquiry_photo(key).await {
                photos.push(entry);
            }
        }
        Site::new(
            &pages.model,
            pages.year,
            &pages.public_url,
            &pages.appearance,
        )
        .in_language(lang)
        .contact_form(fields, invalid, message, &photos)
        .into_string()
    }

    /// Called serially on a blocking worker. A failed rebuild leaves the last good site intact.
    ///
    /// # Errors
    /// Returns an error if discovery or pre-compression failed. A bad icon only emits a warning.
    pub fn refresh(&self, cfg: &Config, content: Content, year: i32) -> io::Result<()> {
        self.rebuild(cfg, Some(content), year, None)
    }

    fn render_content(
        cfg: &Config,
        appearance: &Appearance,
        photos: &mut Library,
        supplied: Option<Content>,
    ) -> io::Result<Content> {
        // The startup model sees filenames before the cache is verified.
        // Auto galleries must also exclude invalid or still-writing photos.
        // Resolve hidden galleries against the same protected copies as the tiles,
        // including on a warm start and a manual refresh.
        let needs_inventory = cfg.galleries == crate::config::Galleries::Auto
            || photos.has_compatibility_inputs()
            || (!cfg.show_placeholders && photos.protected());
        let mut content = match supplied {
            Some(content) if !needs_inventory => content,
            _ => content::load(cfg, photos).map_err(io::Error::other)?,
        };
        content.model["mobilePanorama"] = cfg.mobile_panorama.into();
        content.model["smartLayouts"] = (cfg.smart_layouts && !content.authored_categories).into();
        content.model["homeCovers"] = cfg.home_covers.into();
        content.model["multilingual"] = cfg.multilingual.into();
        photos.populate(
            &mut content.model,
            &content.folders,
            cfg.show_gallery_intros,
            &appearance.photo_text,
            &content.translations,
        );
        // All consumers (including share and enquiry indices) see the same final sequence.
        let languages = Language::available(&content.model);
        for category in content.model["categories"]
            .as_array_mut()
            .expect("validated categories")
        {
            crate::templates::organise_photos(category, appearance);
            photos::label_positions(category, languages);
        }
        if cfg.downloads {
            photos.select_downloads(&cfg.config_dir, &mut content.model);
        }
        Ok(content)
    }

    fn rebuild(
        &self,
        cfg: &Config,
        content: Option<Content>,
        year: i32,
        writes: Option<&photos::Writes>,
    ) -> io::Result<()> {
        let current = self.pages.load_full();
        let mut photos = Library::scan(cfg, Some(&current.photos), writes)?;
        let content = Self::render_content(cfg, &current.appearance, &mut photos, content)?;
        let icon = self
            .icons
            .load(&cfg.config_dir.join("favicon.png"), &current.icon);
        if current.year == year
            && current.icon == icon
            && *current.photos == photos
            && current.model == content.model
            && current.public_url == cfg.public_url
        {
            return Ok(());
        }
        self.pages.store(Arc::new(Pages::render(
            content,
            current.appearance.clone(),
            year,
            icon,
            photos,
            cfg.public_url.clone(),
            Some(&current),
        )?));
        Ok(())
    }

    /// Register watches and reconcile before the listener becomes healthy.
    /// Notifications during reconciliation remain queued for the returned loop.
    ///
    /// # Errors
    /// Returns the initial reconciliation error if a generation cannot be built.
    pub fn watch(self, cfg: Config) -> io::Result<impl Future<Output = ()>> {
        use notify::{
            RecursiveMode::{NonRecursive, Recursive},
            Watcher,
        };
        use std::time::Duration;
        let wake = Arc::new(tokio::sync::Notify::new());
        let signal = wake.clone();
        let writes = Arc::new(photos::Writes::default());
        let events = writes.clone();
        let root = cfg.photos_dir.clone();
        let watcher = notify::RecommendedWatcher::new(
            move |event: notify::Result<notify::Event>| {
                if events.observe(&root, event) {
                    signal.notify_one();
                }
            },
            notify::Config::default().with_follow_symlinks(false),
        );
        let watcher = watcher
            .inspect_err(|error| {
                tracing::warn!("watcher unavailable, polling instead: {}", watch_error_kind(error));
            })
            .ok()
            .map(|mut watcher| {
                for (setting, root, mode) in [
                    ("PHOTOS_DIR", &cfg.photos_dir, Recursive),
                    ("CONFIG_DIR", &cfg.config_dir, NonRecursive),
                    ("CACHE_DIR", &cfg.cache_dir, NonRecursive),
                ] {
                    match root.symlink_metadata() {
                        Ok(meta) if meta.is_dir() => {
                            if let Err(error) = watcher.watch(root, mode) {
                                tracing::warn!(
                                    "cannot watch {setting} ({}). Polling instead. Check folder permissions and system watch limits.",
                                    watch_error_kind(&error)
                                );
                            }
                        }
                        Err(error) if error.kind() != io::ErrorKind::NotFound => {
                            tracing::warn!(
                                "cannot inspect {setting} ({}). Polling instead. Check the folder mapping and parent folder permissions.",
                                error.kind()
                            );
                        }
                        _ => (), // absent roots are reconciled by the periodic scan
                    }
                }
                watcher
            });
        self.rebuild(
            &cfg,
            None,
            time::OffsetDateTime::now_utc().year(),
            Some(&writes),
        )?;
        Ok(async move {
            let _watcher = watcher;
            let inputs = Arc::new(cfg);
            let mut pipeline = photos::Pipeline::new(inputs.encode_concurrency);
            pipeline.reconcile(self.pages.load().photos.clone(), false);
            let mut contention = 0;
            loop {
                pipeline.dispatch();
                let delay = writes.next_poll(&mut contention);
                let retry = tokio::select! {
                    () = pipeline.completed() => {
                        // Also publish when cache notifications are unavailable.
                        wake.notify_one();
                        continue;
                    }
                    // One coalesced notification always reconciles all inputs.
                    // A second notification during the worker run stays pending.
                    () = wake.notified() => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        false
                    },
                    () = tokio::time::sleep(delay) => delay >= Duration::from_secs(30),
                };
                let cfg = inputs.clone();
                let current = self.clone();
                let observed = writes.clone();
                let result = tokio::task::spawn_blocking(move || {
                    current.rebuild(
                        &cfg,
                        None,
                        time::OffsetDateTime::now_utc().year(),
                        Some(&observed),
                    )
                })
                .await;
                if let Err(e) = result.unwrap_or_else(|e| Err(io::Error::other(e))) {
                    tracing::warn!("keeping previous pages after refresh failure: {e}");
                } else {
                    pipeline.reconcile(self.pages.load().photos.clone(), retry);
                }
            }
        })
    }

    /// The no-script gate checks all text including SVG. PNG and WOFF2 are binary.
    #[must_use]
    pub fn text_paths(&self) -> Vec<String> {
        let mut paths: Vec<_> = self
            .pages
            .load()
            .routes
            .iter()
            .filter(|(_, resource)| resource.is_text())
            .map(|(path, _)| path.clone())
            .collect();
        paths.sort();
        paths
    }
}

const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; script-src 'inline-speculation-rules'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

// For each of viewer.js and favourites.js: openssl dgst -sha256 -binary assets/FILE | openssl base64
static GALLERY_CSP: LazyLock<HeaderValue> = LazyLock::new(|| {
    CSP.replace(
        "script-src",
        "script-src 'sha256-fDb8pCQ8ziWIRSZza2X9YUIlh7KBJVDCZwNHwc8HICU=' 'sha256-y6F8xizihmM77iKt/IAfT36YMNjOPSwYBlZfxzd2j4w='",
    )
    .parse()
    .expect("gallery policy")
});

pub(crate) async fn dispatch(State(state): State<AppState>, request: Request) -> Response {
    let api = request.uri().path() == "/api/contact";
    let form = request.uri().path() == "/contact";
    let lang = if form {
        Language::select(&state.pages.load().model, request.uri().query())
    } else {
        ENGLISH
    };
    let mut response = if api || (form && request.method() == Method::POST) {
        crate::contact::handle(&state, request, api, lang).await
    } else if form
        && matches!(*request.method(), Method::GET | Method::HEAD)
        && let Some(response) =
            crate::contact::enquiry(&state, request.uri(), request.method(), lang).await
    {
        response
    } else {
        serve_static(&state, request).await
    };
    let status = response.status();
    let headers = response.headers_mut();
    if status == StatusCode::METHOD_NOT_ALLOWED {
        let allow = if api {
            "POST"
        } else if form {
            "GET, HEAD, POST"
        } else {
            "GET, HEAD"
        };
        headers.insert(header::ALLOW, HeaderValue::from_static(allow));
    }
    add_headers(headers, state.hsts);
    response
}

async fn serve_static(state: &AppState, request: Request) -> Response {
    let (request, _) = request.into_parts();
    let pages = state.pages.load_full();
    let head = request.method == Method::HEAD;
    let read = head || request.method == Method::GET;
    let path = request.uri.path();
    let image = photos::image_route(path).into_path();
    let listing = image
        .as_deref()
        .map(|path| format!("/images/{}", photos::encoded(path)));
    let resource = pages
        .routes
        .get(listing.as_deref().unwrap_or(path))
        .map(|resource| {
            if listing.is_some() {
                return resource;
            }
            let lang = Language::select(&pages.model, request.uri.query());
            if lang.code == ENGLISH.code {
                resource
            } else {
                pages.routes.get(&lang.url(path)).unwrap_or(resource)
            }
        });
    let respond = |resource: &Resource, status| resource.respond(&request.headers, status, head);
    let missing = || respond(&pages.missing, StatusCode::NOT_FOUND);
    if let Some((mode, key)) = path
        .strip_prefix("/download/")
        .and_then(|s| s.split_once('/'))
    {
        let Some(photo) = pages
            .published
            .get(key)
            .filter(|photo| photo.download.segment() == Some(mode))
        else {
            return missing();
        };
        if !read {
            return respond(&pages.wrong_method, StatusCode::METHOD_NOT_ALLOWED);
        }
        return pages
            .photos
            .clone()
            .download(&photo.file, photo.download, &request.headers, head)
            .await
            .unwrap_or_else(missing);
    }
    if !read
        && (resource.is_some()
            || image
                .as_ref()
                .is_some_and(|path| pages.photos.contains(path)))
    {
        respond(&pages.wrong_method, StatusCode::METHOD_NOT_ALLOWED)
    } else if let Some(resource) = resource {
        if let Some(key) = path.strip_prefix("/photo/")
            && pages.enquiry_photo(key).await.is_none()
        {
            return missing();
        }
        respond(resource, StatusCode::OK)
    } else if let Some(path) = image.filter(|path| read && photos::is_image(path)) {
        pages
            .photos
            .clone()
            .serve(
                path,
                request.uri.query().unwrap_or_default().to_owned(),
                &request.headers,
                head,
            )
            .await
            .unwrap_or_else(missing)
    } else {
        missing()
    }
}

fn add_headers(headers: &mut axum::http::HeaderMap, hsts: bool) {
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(CSP));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    if hsts {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
}
