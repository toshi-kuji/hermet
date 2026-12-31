//! What middleware can return (plan 5.6). It also runs outside Workers, so it is tested natively.
//!
//! Middleware cannot deliver content that does not go through the manifest. So the types here have no way to carry a body (HTML).
//! - Request side: `Flow` (continue, stop, redirect)
//! - Response side: `ExtraHeaders` (only adds headers, and only those on the allow list)

use crate::{ExternalUrl, LocalUrl};

/// The status code when stopping. The body is only a short text decided by Hermet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// 403
    Forbidden,
    /// 404 (when you do not want to reveal that something exists)
    NotFound,
    /// 429 (rate limit)
    TooManyRequests,
    /// 503 (temporarily stopped)
    ServiceUnavailable,
}

impl Status {
    pub fn code(self) -> u16 {
        match self {
            Status::Forbidden => 403,
            Status::NotFound => 404,
            Status::TooManyRequests => 429,
            Status::ServiceUnavailable => 503,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Status::Forbidden => "Forbidden",
            Status::NotFound => "Not Found",
            Status::TooManyRequests => "Too Many Requests",
            Status::ServiceUnavailable => "Service Unavailable",
        }
    }
}

/// Middleware's answer on the request side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flow {
    /// Continue to the next middleware, and finally to the App
    Next,
    /// Stop. Hermet decides the body
    Deny(Status),
    /// Redirect. Only to a same-site path (`LocalUrl`; by type, an external URL cannot get in). A screen you want to show should be a manifest page.
    /// 302 for GET and HEAD, 303 for form submissions (navigation). Writes that are not navigation, such as `fetch()`, APIs, and webhooks,
    /// get 503 without a redirect (so that the destination's HTML is not mistaken for "success")
    Redirect(LocalUrl),
    /// Redirect to an external site (payment page, external identity provider, etc.). The site decides the destination and passes it explicitly (`ExternalUrl`).
    /// The status code is chosen the same way as for `Redirect`
    RedirectExternal(ExternalUrl),
}

/// Headers owned by Hermet. Middleware cannot add them (plan 5.6). Kept so that a refusal can give a distinct reason.
const OWNED: &[&str] = &[
    "content-security-policy",
    "content-security-policy-report-only",
    "cache-control",
    "set-cookie",
    "content-type",
    "content-length",
    "content-encoding",
    "transfer-encoding",
    "location",
    "x-content-type-options",
    "referrer-policy",
    "vary",
    "etag",
    "last-modified",
    "expires",
    "age",
    "cache-tag",
];

/// Whether a header is owned by Hermet. Includes those starting with `cf-` and `x-hermet-`.
pub fn owned_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    OWNED.contains(&name.as_str()) || name.starts_with("cf-") || name.starts_with("x-hermet-")
}

/// Headers middleware may add (plan 5.6, D22). Nothing that changes caching, CORS, or body handling.
/// A new header cannot be used until it is added here (fail closed).
const ALLOWED: &[&str] = &[
    // Security
    "permissions-policy",
    "strict-transport-security",
    "cross-origin-opener-policy",
    "cross-origin-resource-policy",
    "x-frame-options",
    // Measurement and reporting
    "server-timing",
    "reporting-endpoints",
    "nel",
    // For search engines
    "x-robots-tag",
];

/// Whether middleware may add this header: those on the allow list, and site-specific ones starting with `x-`
/// (except those owned by Hermet).
pub fn allowed_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !owned_header(&name) && (ALLOWED.contains(&name.as_str()) || name.starts_with("x-"))
}

/// Headers middleware wants to add on the response. Only adds; there is no way to remove or rewrite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraHeaders(Vec<(String, String)>);

/// Why a header could not be added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderRefused {
    /// The name or value contains characters that are not allowed
    Invalid(String),
    /// A header owned by Hermet
    Owned(String),
    /// A header not on the allow list
    NotAllowed(String),
}

impl std::fmt::Display for HeaderRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HeaderRefused::Invalid(n) => write!(
                f,
                "header {n:?} has a character that is not allowed in its name or value"
            ),
            HeaderRefused::Owned(n) => write!(
                f,
                "header {n} is set by Hermet and cannot be added from middleware"
            ),
            HeaderRefused::NotAllowed(n) => write!(
                f,
                "header {n} is not on the list of headers that middleware may add"
            ),
        }
    }
}

impl std::error::Error for HeaderRefused {}

impl ExtraHeaders {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, name: &str, value: &str) -> Result<(), HeaderRefused> {
        let name_ok = !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c));
        let value_ok = value
            .bytes()
            .all(|c| c == b'\t' || (0x20..0x7f).contains(&c));
        if !name_ok || !value_ok {
            return Err(HeaderRefused::Invalid(name.to_string()));
        }
        if owned_header(name) {
            return Err(HeaderRefused::Owned(name.to_ascii_lowercase()));
        }
        if !allowed_header(name) {
            return Err(HeaderRefused::NotAllowed(name.to_ascii_lowercase()));
        }
        self.0.push((name.to_ascii_lowercase(), value.to_string()));
        Ok(())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_headers_are_refused() {
        let mut h = ExtraHeaders::new();
        assert!(h.add("permissions-policy", "camera=()").is_ok());
        assert!(h.add("X-Site-Version", "42").is_ok());
        for name in [
            "Content-Security-Policy",
            "cache-control",
            "Set-Cookie",
            "location",
            "content-type",
            "cf-cache-status",
            "x-hermet-shared-renderer-cache",
            "cache-tag",
        ] {
            assert_eq!(
                h.add(name, "x"),
                Err(HeaderRefused::Owned(name.to_ascii_lowercase())),
                "{name}"
            );
        }
        // Not on the allow list: CORS, anything that changes caching or body handling, unknown headers
        for name in [
            "Access-Control-Allow-Origin",
            "access-control-allow-credentials",
            "link",
            "refresh",
            "clear-site-data",
            "content-disposition",
            "something-new",
        ] {
            assert_eq!(
                h.add(name, "x"),
                Err(HeaderRefused::NotAllowed(name.to_ascii_lowercase())),
                "{name}"
            );
        }
        for name in [
            "Strict-Transport-Security",
            "server-timing",
            "x-robots-tag",
            "X-Frame-Options",
        ] {
            assert!(h.clone().add(name, "x").is_ok(), "{name}");
        }
        // Even if it starts with x-, a header owned by Hermet cannot be added
        assert_eq!(
            h.add("X-Content-Type-Options", "x"),
            Err(HeaderRefused::Owned("x-content-type-options".into()))
        );
        for (name, value) in [
            ("", "x"),
            ("a b", "x"),
            ("a:b", "x"),
            ("x-a", "1\r\nset-cookie: a=1"),
            ("x-a", "あ"),
        ] {
            assert!(
                matches!(h.add(name, value), Err(HeaderRefused::Invalid(_))),
                "{name:?} {value:?}"
            );
        }
        assert_eq!(
            h.iter().collect::<Vec<_>>(),
            vec![
                ("permissions-policy", "camera=()"),
                ("x-site-version", "42")
            ]
        );
    }

    #[test]
    fn status_codes() {
        assert_eq!(Status::TooManyRequests.code(), 429);
        assert_eq!(Status::ServiceUnavailable.message(), "Service Unavailable");
    }
}
