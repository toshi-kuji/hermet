//! Limits declared on a form or an API (`Form::limit`, `Api::limit`): which binding counts, and what the count is kept for.
//!
//! `Limit::brake` is Cloudflare's Rate Limiting binding. It slows a flood down. Cloudflare counts approximately and per
//! location, so more calls than the binding's limit can pass, and a small number is not held by it.

use crate::RateLimit;

/// What a declared limit is counted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitFor {
    /// One count per client: the signed-in user, or the connecting IP of a guest
    Client,
    /// One count for the route, whoever sends
    Route,
}

/// A limit on a form or an API, applied by the Gate before the handler is called. Made with [`Limit::brake`], then
/// `per_client()` or `per_route()`: what the count is kept for is always written.
///
/// ```
/// use hermet::{Limit, RateLimit};
/// const BRAKE: RateLimit = RateLimit::binding("BRAKE");
/// let limit: Limit = Limit::brake(BRAKE).per_client();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    binding: RateLimit,
    kept_for: LimitFor,
}

/// A [`Limit::brake`] that does not yet say what it is counted for. Not a `Limit`: `Form::limit` does not take it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "say what the count is kept for: .per_client() or .per_route()"]
pub struct Brake(RateLimit);

impl Limit {
    /// A brake against floods, counted by a Rate Limiting binding (`bindings::rate_limit()` in `cloudflare.rs`; the
    /// binding holds the limit and the period). `binding`: the typed constant (`hermet::bindings!()`) or a plain name.
    ///
    /// Cloudflare counts approximately and per location: more calls than the limit can pass before the first one is
    /// refused. It is for cutting a flood, not for holding a number such as "10 emails an hour".
    pub fn brake(binding: impl Into<RateLimit>) -> Brake {
        Brake(binding.into())
    }

    /// The binding that counts.
    pub fn binding(&self) -> RateLimit {
        self.binding
    }

    /// What the count is kept for.
    pub fn kept_for(&self) -> LimitFor {
        self.kept_for
    }
}

impl Brake {
    /// One count per client: the user's ID when signed in, otherwise the connecting IP (`cf-connecting-ip`, which
    /// Cloudflare sets; no other header is read). Many people can share one IP, so this suits a loose brake and not a
    /// small number. Requests that carry no IP (`hermet dev`) share one count.
    pub fn per_client(self) -> Limit {
        Limit { binding: self.0, kept_for: LimitFor::Client }
    }

    /// One count for the route, whoever sends. It protects what the route feeds; one sender who uses it up stops
    /// everyone until the period ends.
    pub fn per_route(self) -> Limit {
        Limit { binding: self.0, kept_for: LimitFor::Route }
    }
}

/// The key a declared limit counts under: the method and the route's path first, so that two routes that use one
/// binding do not share a count, then what the count is kept for. `user` is the signed-in user's ID and `ip` the
/// connecting IP; a client with neither is counted under one key.
pub fn limit_key(method: &str, path: &str, kept_for: LimitFor, user: Option<&str>, ip: Option<&str>) -> String {
    match (kept_for, user, ip) {
        (LimitFor::Route, _, _) => format!("{method} {path} route"),
        (LimitFor::Client, Some(user), _) => format!("{method} {path} user:{user}"),
        (LimitFor::Client, None, Some(ip)) => format!("{method} {path} ip:{ip}"),
        (LimitFor::Client, None, None) => format!("{method} {path} client:unknown"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_carries_the_route_and_what_it_is_kept_for() {
        const BRAKE: RateLimit = RateLimit::binding("BRAKE");
        let (client, route) = (Limit::brake(BRAKE).per_client(), Limit::brake("OTHER").per_route());
        assert_eq!((client.binding().name(), client.kept_for()), ("BRAKE", LimitFor::Client));
        assert_eq!((route.binding().name(), route.kept_for()), ("OTHER", LimitFor::Route));

        assert_eq!(limit_key("POST", "/contact", LimitFor::Route, Some("u1"), Some("203.0.113.7")), "POST /contact route");
        // A signed-in user is counted as the user, whatever the IP
        assert_eq!(limit_key("POST", "/contact", LimitFor::Client, Some("u1"), Some("203.0.113.7")), "POST /contact user:u1");
        assert_eq!(limit_key("POST", "/contact", LimitFor::Client, None, Some("203.0.113.7")), "POST /contact ip:203.0.113.7");
        assert_eq!(limit_key("POST", "/contact", LimitFor::Client, None, None), "POST /contact client:unknown");
        // Two routes, or two methods at one path, never share a key
        assert_ne!(limit_key("POST", "/a", LimitFor::Client, None, Some("203.0.113.7")), limit_key("POST", "/b", LimitFor::Client, None, Some("203.0.113.7")));
        assert_ne!(limit_key("GET", "/a", LimitFor::Route, None, None), limit_key("POST", "/a", LimitFor::Route, None, None));
        // A user whose ID looks like an IP is not counted with that IP
        assert_ne!(limit_key("POST", "/a", LimitFor::Client, Some("203.0.113.7"), None), limit_key("POST", "/a", LimitFor::Client, None, Some("203.0.113.7")));
    }
}
