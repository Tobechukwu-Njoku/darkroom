//! Darkroom server. The router lives here so tests can call it without binding a port.

mod appearance;
pub mod config;
mod contact;
pub mod content;
pub mod dotenv;
mod favicon;
pub mod hints;
pub mod jsenv;
mod language;
mod pages;
pub mod photos;
pub mod placeholders;
mod publication;
mod representation;
mod templates;
mod typography;
mod unraid;
pub mod vars;

use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

pub use favicon::check_favicon;
pub use pages::AppState;
pub use publication::{
    check_publication, check_publication_html, check_publication_with_duplicates,
};
pub use unraid::check_unraid;

use axum::Router;

use crate::config::Config;
use crate::content::{Content, ContentError, Diagnostic};
use crate::jsenv::Env;
use crate::photos::{DirPhotos, NoPhotos};

/// Port used when `PORT` is unset, blank or not a valid port number. Same default as the Node server.
pub const DEFAULT_PORT: u16 = 8080;

/// Body of `GET /healthz`.
pub const HEALTHZ_BODY: &str = "ok\n";

/// Build the bundled site without inspecting the filesystem or process environment.
///
/// # Panics
/// The embedded default configuration must be valid and compressible.
#[must_use]
pub fn default_state() -> AppState {
    let cfg = Config::from_env(&Env::empty(), &content::default_gallery_ids())
        .expect("valid built-in configuration");
    AppState::prepare(
        content::build(&cfg, &NoPhotos),
        time::OffsetDateTime::now_utc().year(),
        None,
    )
    .expect("valid embedded site")
}

/// The bundled site, shared across requests in router tests.
pub fn router() -> Router {
    static STATE: LazyLock<AppState> = LazyLock::new(default_state);
    router_with(STATE.clone())
}

/// All static GET/HEAD routes are resolved from the same swappable resource map.
pub fn router_with(state: AppState) -> Router {
    Router::new()
        .fallback(pages::dispatch)
        .layer(axum::extract::DefaultBodyLimit::max(contact::MAX_UNITS * 4))
        .with_state(state)
}

/// Reads a port from the raw value of `PORT`.
///
/// Like the Node server's `env()` helper, surrounding whitespace is trimmed and a missing or blank value
/// means the default. Unlike Node, which crashes on an unparseable port, anything that is not a `u16`
/// also falls back to the default.
#[must_use]
pub fn parse_port(raw: Option<&str>) -> u16 {
    raw.map(jsenv::js_trim)
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

/// The environment the server runs from: the process environment, with `.env` merged underneath it
/// for local runs.
///
/// # Errors
///
/// Returns the I/O error if the optional `.env` entry cannot be read.
pub fn environment() -> io::Result<Env> {
    environment_at(Path::new("."))
}

/// Loads the process environment and the optional `.env` under `app_root`.
///
/// # Errors
///
/// Returns the I/O error if the optional `.env` entry cannot be read.
pub fn environment_at(app_root: &Path) -> io::Result<Env> {
    let mut env = Env::from_process();
    dotenv::merge_file(&mut env, &resolve_path(app_root).join(".env"))?;
    Ok(env)
}

/// Resolves against the working directory and collapses dot segments without inspecting files.
fn resolve_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    };
    let mut normalized = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if normalized.ends_with("..") || normalized.as_os_str().is_empty() =>
            {
                normalized.push("..");
            }
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(part.as_os_str()),
        }
    }
    normalized
}

/// Reads an optional file. A dangling symlink is an existing entry with an unreadable target.
fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
            Ok(_) => Err(error),
        },
        Err(error) => Err(error),
    }
}

/// A configuration or content problem that prevents startup.
#[derive(Debug)]
pub enum StartupError {
    /// The optional appearance file exists but cannot be used.
    Appearance(io::Error),
    /// The SMTP port is invalid.
    Mail(config::InvalidSmtpPort),
    /// The configured content override cannot be used.
    Content {
        /// The fatal override error.
        source: ContentError,
        /// A warning to report if a legacy override was also present.
        legacy_warning: Option<Diagnostic>,
    },
}

impl std::fmt::Display for StartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Mail(error) => error.fmt(f),
            Self::Appearance(error) => {
                write!(f, "Appearance (Unraid Path 03: Config → /config): {error}")
            }
            Self::Content { source, .. } => source.fmt(f),
        }
    }
}

impl std::error::Error for StartupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Mail(error) => Some(error),
            Self::Appearance(error) => Some(error),
            Self::Content { source, .. } => Some(source),
        }
    }
}

/// Resolves configuration and content using the working directory as app root.
///
/// # Errors
///
/// Returns a startup error if configuration or a content override cannot be used.
pub fn startup(env: &Env) -> Result<(Config, Content), StartupError> {
    startup_at(env, Path::new("."))
}

/// Resolves configuration and content using `app_root` for default directory paths.
///
/// # Errors
///
/// Returns a startup error if configuration or a content override cannot be used.
pub fn startup_at(env: &Env, app_root: &Path) -> Result<(Config, Content), StartupError> {
    let mut cfg = Config::from_env_at(env, &content::default_gallery_ids(), app_root)
        .map_err(StartupError::Mail)?;
    let photos = DirPhotos::with_locale(cfg.photos_dir.clone(), env.process_locale());
    let legacy = cfg.legacy_content_js();
    let legacy_warning = legacy
        .symlink_metadata()
        .ok()
        .map(|_| Diagnostic::LegacyContentJs(legacy.display().to_string()));
    let mut content = match content::load(&cfg, &photos) {
        Ok(content) => content,
        Err(source) => {
            return Err(StartupError::Content {
                source,
                legacy_warning,
            });
        }
    };
    if let Some(warning) = legacy_warning {
        content.diagnostics.push(warning);
    }
    cfg.appearance
        .load(&cfg.config_dir)
        .map_err(StartupError::Appearance)?;
    Ok((cfg, content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request, http::StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn get_path(path: &str) -> (StatusCode, Vec<String>, Vec<u8>) {
        let res = router()
            .oneshot(Request::get(path).body(Body::empty()).expect("request"))
            .await
            .expect("infallible");
        let status = res.status();
        let headers = res
            .headers()
            .iter()
            .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap_or("?")))
            .collect();
        let body = res.into_body().collect().await.expect("body").to_bytes();
        (status, headers, body.to_vec())
    }

    #[tokio::test]
    async fn healthz_answers_200_with_fixed_body() {
        let (status, _, body) = get_path("/healthz").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, HEALTHZ_BODY.as_bytes());
    }

    #[tokio::test]
    async fn unknown_path_is_404() {
        let (status, _, _) = get_path("/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn javascript_routes_are_retired() {
        for path in ["/content.js", "/app.js", "/style.css"] {
            let (status, _, body) = get_path(path).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(body, b"Not Found");
        }
    }

    #[tokio::test]
    async fn placeholder_tiles_are_served_from_the_binary() {
        let (status, headers, body) = get_path("/assets/placeholders/tile-1.svg").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers.contains(&"content-type: image/svg+xml".to_owned()),
            "{headers:?}"
        );
        assert_eq!(body, placeholders::TILES[0].bytes);

        let (missing, _, _) = get_path("/assets/placeholders/tile-9.svg").await;
        assert_eq!(missing, StatusCode::NOT_FOUND);
        let (traversal, _, _) = get_path("/assets/placeholders/..%2f..%2fdefaults.json").await;
        assert_eq!(traversal, StatusCode::NOT_FOUND);
    }

    #[test]
    fn port_falls_back_on_missing_or_bad_values() {
        for raw in [
            None,
            Some(""),
            Some("   "),
            Some("abc"),
            Some("-1"),
            Some("65536"),
            Some("80x"),
        ] {
            assert_eq!(parse_port(raw), DEFAULT_PORT, "{raw:?}");
        }
    }

    #[test]
    fn port_reads_valid_values() {
        assert_eq!(parse_port(Some("18081")), 18081);
        assert_eq!(parse_port(Some(" 9000 \n")), 9000);
        assert_eq!(parse_port(Some("0")), 0);
    }
}
