//! Both contact endpoints share validation, rate limits and delivery.
mod limit;
mod mail;

use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::{
    body::Bytes,
    extract::{ConnectInfo, FromRequest, Request},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use lettre::Address;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::{AppState, Config, config::is_email, jsenv::js_trim, language::Language};
use limit::Limiter;
pub(crate) use limit::Proxies;
use mail::Mailer;

/// Check credential presence and address syntax without building a transport.
pub(crate) fn has_mail_settings(cfg: &Config) -> bool {
    Mailer::addresses(cfg).is_ok()
}

pub(crate) const MAX_UNITS: usize = 20_000;
pub(crate) const MAX_FAVOURITES: usize = 20;
pub(crate) const MAX_KEY: usize = 320;

pub(crate) struct Contact {
    proxies: Option<Proxies>,
    limiter: Limiter,
    mailer: Result<Mailer, Failure>,
}

impl std::fmt::Debug for Contact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Contact").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy)]
enum Failure {
    Method,
    BadRequest,
    MissingPhoto,
    Invalid([bool; 3]),
    Limited,
    Unavailable,
    Delivery,
}

impl Failure {
    fn detail(self) -> (StatusCode, &'static str) {
        match self {
            Self::Method => (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed"),
            Self::BadRequest => (StatusCode::BAD_REQUEST, "Bad request"),
            Self::MissingPhoto => (StatusCode::BAD_REQUEST, "Your message was not sent."),
            Self::Invalid(_) => (StatusCode::BAD_REQUEST, "Please fill in every field."),
            Self::Limited => (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many messages. Please try again later.",
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Messages can't be sent right now. Please try again later.",
            ),
            Self::Delivery => (
                StatusCode::BAD_GATEWAY,
                "Your message could not be sent. Please try again later.",
            ),
        }
    }
}

#[derive(Default)]
pub(crate) struct Fields {
    pub name: String,
    pub email: String,
    pub message: String,
    pub selection: Selection,
    honeypot: bool,
}

#[derive(Clone, Default)]
pub(crate) enum Selection {
    #[default]
    None,
    Single(String),
    Favourites(Vec<String>),
    Invalid,
}

impl Selection {
    // A repeated single, mixed forms or an overfull list must never fall
    // through to a general message or send just a prefix of the selection.
    fn add(&mut self, key: Cow<'_, str>, favourite: bool) {
        if favourite && matches!(self, Self::None) {
            *self = Self::Favourites(Vec::new());
        }
        match self {
            Self::None => *self = Self::Single(key.into_owned()),
            Self::Favourites(keys)
                if favourite
                    && keys.len() < MAX_FAVOURITES
                    && !key.is_empty()
                    && key.len() <= MAX_KEY
                    && !keys.iter().any(|k| k == &key) =>
            {
                keys.push(key.into_owned());
            }
            _ => *self = Self::Invalid,
        }
    }

    pub(crate) fn keys(&self) -> &[String] {
        match self {
            Self::None | Self::Invalid => &[],
            Self::Single(key) => std::slice::from_ref(key),
            Self::Favourites(keys) => keys,
        }
    }
}

impl Fields {
    fn parse(body: &str, api: bool, headers: &HeaderMap) -> Option<Self> {
        // Axum already bounds wire bytes. Count the entire decoded form, including
        // separators and unknown fields. A '+' and its decoded space cost one unit.
        // Parse the original form below so escaped '&' and '=' stay in field values.
        let decoded = if api {
            Cow::Borrowed(body)
        } else {
            percent_decode_str(body).decode_utf8_lossy()
        };
        if decoded.encode_utf16().count() > MAX_UNITS {
            return None;
        }
        let mut fields = Self::default();
        if api {
            let data: Value = serde_json::from_str(body).ok()?;
            fields.honeypot = truthy(&data["company"]);
            fields.name = field(&data["name"]);
            fields.email = field(&data["email"]);
            fields.message = field(&data["message"]);
        } else {
            let mime = headers
                .get(header::CONTENT_TYPE)?
                .to_str()
                .ok()?
                .split(';')
                .next()?;
            if !mime
                .trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
            {
                return None;
            }
            for (key, value) in url::form_urlencoded::parse(body.as_bytes()) {
                match key.as_ref() {
                    "name" => fields.name = value.into_owned(),
                    "email" => fields.email = value.into_owned(),
                    // Native textarea maxlength counts LF, but browsers submit CRLF.
                    "message" => fields.message = value.replace("\r\n", "\n").replace('\r', "\n"),
                    "company" => fields.honeypot |= !value.is_empty(),
                    "photo" => fields.selection.add(value, false),
                    "favourite" => fields.selection.add(value, true),
                    _ => (),
                }
            }
        }
        Some(fields)
    }

    fn normalized(&self) -> Self {
        fn cut(value: &str, limit: usize) -> String {
            String::from_utf16_lossy(
                &js_trim(value)
                    .encode_utf16()
                    .take(limit)
                    .collect::<Vec<_>>(),
            )
        }
        Self {
            name: cut(&self.name, 100),
            email: cut(&self.email, 200),
            message: cut(&self.message, 5000),
            selection: self.selection.clone(),
            honeypot: self.honeypot,
        }
    }

    fn validate(&self) -> Result<Address, Failure> {
        let reply = self
            .email
            .parse::<Address>()
            .ok()
            .filter(|_| is_email(&self.email));
        let missing_name = self.name.is_empty();
        let missing_message = self.message.is_empty();
        match reply {
            Some(address) if !missing_name && !missing_message => Ok(address),
            other => Err(Failure::Invalid([
                missing_name,
                other.is_none(),
                missing_message,
            ])),
        }
    }
}

// Node reads String(data.field || '') and tests company for JavaScript truthiness.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn field(value: &Value) -> String {
    fn string(value: &Value) -> String {
        match value {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            Value::Array(items) => items.iter().map(string).collect::<Vec<_>>().join(","),
            Value::Object(_) => "[object Object]".into(),
            _ => value.to_string(),
        }
    }
    if truthy(value) {
        string(value)
    } else {
        String::new()
    }
}

impl Contact {
    pub(crate) fn new(cfg: Option<&Config>) -> Self {
        let mailer = cfg.ok_or(Failure::Unavailable).and_then(Mailer::new);
        if cfg.is_some() {
            match &mailer {
                Ok(_) => tracing::info!("contact form is configured"),
                Err(Failure::Unavailable) => tracing::info!(
                    "contact form is OFF. To enable it, set CONTACT_TO, GMAIL_USER and GMAIL_APP_PASSWORD. Use a Gmail app password."
                ),
                Err(_) => tracing::info!(
                    "contact form is OFF. Check the email addresses in CONTACT_TO and GMAIL_USER and the server name in SMTP_HOST."
                ),
            }
        }
        Self {
            proxies: cfg
                .filter(|cfg| cfg.trust_proxy)
                .map(|cfg| cfg.proxies.clone()),
            limiter: Limiter::default(),
            mailer,
        }
    }

    async fn submit(
        &self,
        state: &AppState,
        fields: &Fields,
        peer: Option<IpAddr>,
        headers: &HeaderMap,
    ) -> Result<(), Failure> {
        if fields.honeypot {
            return Ok(());
        }
        if matches!(fields.selection, Selection::Invalid) {
            return Err(Failure::MissingPhoto);
        }
        let photos = state
            .published_photos(fields.selection.keys())
            .await
            .ok_or(Failure::MissingPhoto)?;
        let reply = fields.validate()?;
        let ip = match (&self.proxies, peer) {
            (Some(proxies), Some(peer)) => proxies.client(peer, headers),
            (None, Some(peer)) => peer.to_canonical(),
            (_, None) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        };
        if !self.limiter.allows(ip) {
            return Err(Failure::Limited);
        }
        match &self.mailer {
            Ok(mailer) => mailer.send(fields, reply, &photos).await,
            Err(error) => Err(*error),
        }
    }
}

pub(crate) async fn enquiry(
    state: &AppState,
    uri: &Uri,
    method: &Method,
    lang: &'static Language,
) -> Option<Response> {
    let mut fields = Fields::default();
    for (key, value) in url::form_urlencoded::parse(uri.query()?.as_bytes()) {
        if key == "photo" {
            fields.selection.add(value, false);
        }
    }
    if matches!(fields.selection, Selection::None) {
        return None;
    }
    let html = state.contact_form(lang, &fields, [false; 3], None).await;
    let length = html.len();
    let body = if method == Method::HEAD {
        String::new()
    } else {
        html
    };
    let mut response = ([(header::CACHE_CONTROL, "no-store")], Html(body)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, length.into());
    Some(response)
}

pub(crate) async fn handle(
    state: &AppState,
    mut request: Request,
    api: bool,
    lang: &'static Language,
) -> Response {
    let mut fields = Fields::default();
    let result = if request.method() == Method::POST {
        // Router-only calls without listener metadata share one untrusted bucket.
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip());
        let headers = std::mem::take(request.headers_mut());
        if let Ok(bytes) = Bytes::from_request(request, &()).await
            && let Ok(text) = std::str::from_utf8(&bytes)
            && let Some(parsed) = Fields::parse(text, api, &headers)
        {
            fields = parsed;
            state
                .contact
                .submit(state, &fields.normalized(), peer, &headers)
                .await
        } else {
            Err(Failure::BadRequest)
        }
    } else {
        Err(Failure::Method)
    };
    match result {
        Err(Failure::Unavailable) => {
            tracing::warn!("contact mail requires CONTACT_TO, GMAIL_USER and GMAIL_APP_PASSWORD");
        }
        Err(Failure::Delivery) => tracing::warn!("contact mail delivery failed"),
        _ => (),
    }
    let mut response = if api {
        let (status, body) = match result {
            Ok(()) => (StatusCode::OK, json!({"ok": true})),
            Err(error) => {
                let (status, message) = error.detail();
                (status, json!({"error": message}))
            }
        };
        (
            status,
            [(header::CONTENT_TYPE, "application/json")],
            body.to_string(),
        )
            .into_response()
    } else if let Err(error) = result {
        let invalid = if let Failure::Invalid(fields) = error {
            fields
        } else {
            [false; 3]
        };
        let message = Some(error.detail().1);
        Html(state.contact_form(lang, &fields, invalid, message).await).into_response()
    } else {
        Redirect::to(&lang.url("/thanks")).into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favourites_reject_overflow_instead_of_truncating() {
        let mut selection = Selection::default();
        for n in 0..MAX_FAVOURITES {
            selection.add(Cow::Owned(n.to_string()), true);
        }
        assert_eq!(selection.keys().len(), MAX_FAVOURITES);
        selection.add(Cow::Borrowed("one more"), true);
        assert!(matches!(selection, Selection::Invalid));
    }

    #[test]
    fn trim_then_slice_in_utf16_units_like_node() {
        let fields = Fields {
            name: format!("  {}🙂", "a".repeat(99)),
            email: format!("{}@x.example  ", "a".repeat(200)),
            message: format!("\u{feff}{}end", "🙂".repeat(2500)),
            ..Fields::default()
        }
        .normalized();
        assert_eq!(fields.name, format!("{}�", "a".repeat(99)));
        assert_eq!(fields.email, "a".repeat(200));
        assert_eq!(fields.message, "🙂".repeat(2500));
        assert!(matches!(
            fields.validate(),
            Err(Failure::Invalid([false, true, false]))
        ));
    }
}
