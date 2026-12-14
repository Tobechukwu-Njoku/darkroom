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
    Config, Content, HEALTHZ_BODY, content, favicon, jsenv::Env, photos::DirPhotos, placeholders,
    representation::Resource, templates::Site,
};

const FONT: &[u8] = include_bytes!("../assets/InterVariable.woff2");
const DAY: &str = "public, max-age=86400";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const HTML: &str = "text/html; charset=utf-8";
const PLAIN: &str = "text/plain; charset=utf-8";

pub(crate) static FONT_PATH: LazyLock<String> =
    LazyLock::new(|| asset_path("InterVariable", "woff2", FONT));

fn asset_path(name: &str, ext: &str, data: &[u8]) -> String {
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
    model: serde_json::Value,
    year: i32,
    icon: Bytes,
    routes: HashMap<String, Resource>,
    missing: Resource,
    wrong_method: Resource,
}

impl Pages {
    fn render(content: Content, year: i32, icon: Bytes) -> io::Result<Self> {
        let mut routes = HashMap::new();
        let site = Site::new(&content.model, year);
        let page = |html: maud::Html| Resource::text(HTML, "no-cache", html.into_string().into());
        for (index, category) in site.galleries.iter().enumerate() {
            let resource = page(site.gallery(index, category))?;
            if index == 0 {
                routes.insert("/".into(), resource.clone());
                routes.insert("/index.html".into(), resource.clone());
            }
            let id = category["id"].as_str().expect("validated gallery");
            routes.insert(format!("/{id}"), resource);
        }
        routes.insert("/about".into(), page(site.about())?);
        routes.insert("/contact".into(), page(site.contact())?);
        routes.insert("/thanks".into(), page(site.thanks())?);
        routes.insert("/sitemap".into(), page(site.sitemap())?);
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
        routes.insert(
            FONT_PATH.clone(),
            Resource::binary("font/woff2", IMMUTABLE, Bytes::from_static(FONT)),
        );
        routes.insert(
            "/assets/Inter-OFL.txt".into(),
            Resource::text(PLAIN, DAY, include_str!("../assets/OFL.txt").into())?,
        );
        for tile in placeholders::TILES {
            let mut resource = Resource::text(
                placeholders::CONTENT_TYPE,
                IMMUTABLE,
                Bytes::from_static(tile.bytes),
            )?;
            routes.insert(tile_path(tile), resource.clone());
            resource.cache = DAY;
            routes.insert(format!("/{}", tile.path), resource);
        }
        Ok(Self {
            model: content.model,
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
    hsts: bool,
}

impl AppState {
    /// # Errors
    /// Returns an error if pre-compression failed. A bad icon only emits a warning.
    pub fn new(cfg: &Config, content: Content, year: i32) -> io::Result<Self> {
        Self::prepare(content, year, Some(cfg))
    }

    pub(crate) fn prepare(content: Content, year: i32, cfg: Option<&Config>) -> io::Result<Self> {
        let icons = Arc::new(favicon::Loader::default());
        let mut icon = Bytes::from_static(favicon::BUNDLED);
        if let Some(cfg) = cfg {
            icon = icons.load(&cfg.config_dir.join("favicon.png"), &icon);
        }
        Ok(Self {
            icons,
            pages: Arc::new(ArcSwap::from_pointee(Pages::render(content, year, icon)?)),
            hsts: cfg.is_some_and(|cfg| cfg.http.hsts_enabled),
        })
    }

    /// Called serially on a blocking worker. A failed rebuild leaves the last good site intact.
    ///
    /// # Errors
    /// Returns an error if pre-compression failed. A bad icon only emits a warning.
    pub fn refresh(&self, cfg: &Config, content: Content, year: i32) -> io::Result<()> {
        let current = self.pages.load();
        let icon = self
            .icons
            .load(&cfg.config_dir.join("favicon.png"), &current.icon);
        if current.year != year || current.model != content.model || current.icon != icon {
            self.pages
                .store(Arc::new(Pages::render(content, year, icon)?));
        }
        Ok(())
    }

    /// Poll for content, icon and UTC year changes away from request workers. A single
    /// producer commits generations in order, even if a rebuild takes longer than a tick.
    pub async fn watch(self, cfg: Config, env: Env) {
        let photos = DirPhotos::with_locale(cfg.photos_dir.clone(), env.process_locale());
        drop(env);
        let inputs = Arc::new((cfg, photos));
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            let inputs = inputs.clone();
            let current = self.clone();
            let result = tokio::task::spawn_blocking(move || {
                let (cfg, photos) = inputs.as_ref();
                let content = content::load(cfg, photos).map_err(io::Error::other)?;
                current.refresh(cfg, content, time::OffsetDateTime::now_utc().year())
            })
            .await;
            if let Err(e) = result.unwrap_or_else(|e| Err(io::Error::other(e))) {
                tracing::warn!("keeping previous pages after refresh failure: {e}");
            }
        }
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

pub(crate) async fn dispatch(State(state): State<AppState>, request: Request) -> Response {
    // Exact lookup only. No path decoding, filesystem access or reflection of Host.
    let pages = state.pages.load();
    let head = request.method() == Method::HEAD;
    let (resource, status) = match pages.routes.get(request.uri().path()) {
        None => (&pages.missing, StatusCode::NOT_FOUND),
        Some(resource) if head || request.method() == Method::GET => (resource, StatusCode::OK),
        Some(_) => (&pages.wrong_method, StatusCode::METHOD_NOT_ALLOWED),
    };
    let mut response = resource.respond(request.headers(), status, head);
    let headers = response.headers_mut();
    if status == StatusCode::METHOD_NOT_ALLOWED {
        headers.insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
    }
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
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
    if state.hsts {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    response
}
