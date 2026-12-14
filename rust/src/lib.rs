//! Darkroom server. The router lives here so tests can call it without binding a port.

use axum::{Router, routing::get};

/// Port used when `PORT` is unset, blank or not a valid port number. Same default as the Node server.
pub const DEFAULT_PORT: u16 = 8080;

/// Body of `GET /healthz`.
pub const HEALTHZ_BODY: &str = "ok\n";

/// Every route the server answers.
pub fn router() -> Router {
    Router::new().route("/healthz", get(healthz))
}

async fn healthz() -> &'static str {
    HEALTHZ_BODY
}

/// Reads a port from the raw value of `PORT`.
///
/// Like the Node server's `env()` helper, surrounding whitespace is trimmed and a missing or blank value
/// means the default. Unlike Node, which crashes on an unparseable port, anything that is not a `u16`
/// also falls back to the default.
#[must_use]
pub fn parse_port(raw: Option<&str>) -> u16 {
    raw.map(str::trim)
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request, http::StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[tokio::test]
    async fn healthz_answers_200_with_fixed_body() {
        let res = router()
            .oneshot(
                Request::get("/healthz")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("infallible");
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.expect("body").to_bytes();
        assert_eq!(&body[..], HEALTHZ_BODY.as_bytes());
    }

    #[tokio::test]
    async fn unknown_path_is_404() {
        let res = router()
            .oneshot(Request::get("/nope").body(Body::empty()).expect("request"))
            .await
            .expect("infallible");
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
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
