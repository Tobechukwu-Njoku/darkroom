//! Darkroom server. The router lives here so tests can call it without binding a port.

pub mod config;
pub mod content;
pub mod dotenv;
pub mod jsenv;
pub mod photos;
pub mod placeholders;
pub mod vars;

use std::sync::Arc;

use axum::{
    Router,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

use crate::config::Config;
use crate::content::{Content, ContentError};
use crate::jsenv::Env;
use crate::photos::{DirPhotos, NoPhotos};

/// Port used when `PORT` is unset, blank or not a valid port number. Same default as the Node server.
pub const DEFAULT_PORT: u16 = 8080;

/// Body of `GET /healthz`.
pub const HEALTHZ_BODY: &str = "ok\n";

/// Everything a request needs. One `ArcSwap` replaces this when the page map becomes swappable;
/// until then it is built once at startup.
#[derive(Debug, Clone)]
pub struct AppState {
    /// The content model.
    pub content: Arc<Content>,
}

/// Every route the server answers, with the content built from an empty environment and no photos.
///
/// Tests and the no-script check call this, so it must not read the process environment or the
/// filesystem: the model it serves is the one `defaults.json` alone describes.
pub fn router() -> Router {
    let content = content::build(
        &Config::from_env(&Env::empty(), &content::default_gallery_ids()),
        &NoPhotos,
    );
    router_with(AppState {
        content: Arc::new(content),
    })
}

/// Every route the server answers, over a given state.
pub fn router_with(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        // Retired as soon as pages are rendered server-side (design §5.1). It exists in this
        // change only so `ci/content-diff.sh` can compare the two servers' models live, which is
        // checklist item 15 and the whole reason config and content ship before the pages.
        .route("/content.js", get(content_js))
        .route("/assets/placeholders/{file}", get(placeholder))
        .with_state(state)
}

async fn healthz() -> &'static str {
    HEALTHZ_BODY
}

async fn content_js(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/javascript; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        state.content.to_content_js(),
    )
}

async fn placeholder(axum::extract::Path(file): axum::extract::Path<String>) -> Response {
    let Some(tile) = placeholders::by_path(&format!("assets/placeholders/{file}")) else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(placeholders::CONTENT_TYPE),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            ),
        ],
        tile.bytes,
    )
        .into_response()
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
#[must_use]
pub fn environment() -> Env {
    let mut env = Env::from_process();
    dotenv::merge_file(&mut env, std::path::Path::new(".env"));
    env
}

/// Resolves the configuration and the content model from an environment, reading `PHOTOS_DIR` and
/// `CONFIG_DIR` from disk.
///
/// # Errors
///
/// [`ContentError`] when `$CONFIG_DIR/content.json` exists and cannot be used. Design §5.1: that
/// is a startup failure, not a fallback.
pub fn startup(env: &Env) -> Result<(Config, Content), ContentError> {
    let cfg = Config::from_env(env, &content::default_gallery_ids());
    let photos = DirPhotos::new(cfg.photos_dir.clone());
    let content = content::load(&cfg, &photos)?;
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
    async fn content_js_serves_the_model_the_node_route_does() {
        let (status, headers, body) = get_path("/content.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers.contains(&"cache-control: no-store".to_owned()),
            "{headers:?}"
        );
        assert!(
            headers.contains(&"content-type: text/javascript; charset=utf-8".to_owned()),
            "{headers:?}"
        );
        let text = String::from_utf8(body).expect("utf-8");
        assert!(text.starts_with("window.PORTFOLIO = {\n"));
        assert!(text.ends_with("};\n"));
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
