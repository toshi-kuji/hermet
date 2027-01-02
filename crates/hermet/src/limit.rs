//! Limits on a form or an API (`Form::limit`, `Api::limit`, and the calls `Deps::limit` and `Deps::limit_exact`): what
//! counts, and what the count is kept for.
//!
//! Two limiters with different jobs:
//!
//! - `Limit::brake` is Cloudflare's Rate Limiting binding. It slows a flood down. Cloudflare counts approximately and
//!   per location, so more calls than the binding's limit can pass, and a small number is not held by it.
//! - `Limit::exact` is a count in the site's D1 (2026-12-06, #89 step 2). It holds a number ("10 an hour"): the
//!   statement that checks the count is the one that adds to it, so two requests at once cannot both take the last
//!   place. It costs one write to D1 per call that passes.
//!
//! A brake written before an exact limit runs first, so that a flood is cut before it becomes a flood of writes.

use crate::{RateLimit, D1};

/// What a declared limit is counted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitFor {
    /// One count per client: the logged-in user, or the connecting IP of a guest
    Client,
    /// One count for the route, whoever sends
    Route,
}

/// A limit on a form or an API, applied by the Gate before the handler is called. Made with [`Limit::brake`] or
/// [`Limit::exact`], then `per_client()` or `per_route()`: what the count is kept for is always written.
///
/// ```
/// use hermet::{Limit, RateLimit};
/// const BRAKE: RateLimit = RateLimit::binding("BRAKE");
/// let limit: Limit = Limit::brake(BRAKE).per_client();
/// ```
#[derive(Clone, Copy)]
pub struct Limit {
    counted: Counted,
    kept_for: LimitFor,
    /// The code that counts, the same for every limit. Reached through a limit, so that it is in the Worker of a site that
    /// declares one alone. No part of what a limit is: two limits are compared, and shown, without it
    pub(crate) refuse: crate::runtime::RefuseByLimit,
}

impl PartialEq for Limit {
    fn eq(&self, other: &Self) -> bool {
        (self.counted, self.kept_for) == (other.counted, other.kept_for)
    }
}

impl Eq for Limit {}

impl std::fmt::Debug for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limit")
            .field("counted", &self.counted)
            .field("kept_for", &self.kept_for)
            .finish()
    }
}

/// What counts the calls of a [`Limit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    /// A Rate Limiting binding: approximate, a brake
    Brake(RateLimit),
    /// A count in D1: exact
    Exact(Exact),
}

/// The length of the window an exact limit counts in. Windows are fixed: `Per::Hour` is each hour of the clock (UTC),
/// from :00 to :00.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Per {
    Minute,
    Hour,
    Day,
    /// Any other length, in seconds (at least 1)
    Seconds(u32),
}

impl Per {
    /// The window's length in seconds (at least 1).
    pub fn seconds(self) -> u64 {
        match self {
            Per::Minute => 60,
            Per::Hour => 3600,
            Per::Day => 86400,
            Per::Seconds(seconds) => u64::from(seconds.max(1)),
        }
    }
}

/// An exact limit: at most `limit` calls per window under one key, counted in the D1 database `db`. Made with
/// [`Limit::exact`]. Given `per_client()` or `per_route()` it is a [`Limit`] for `Form::limit` and `Api::limit`; as it
/// is, it is what `Deps::limit_exact` takes with a key of the handler's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "say what the count is kept for (.per_client() or .per_route()), or pass it to deps.limit_exact with a key"]
pub struct Exact {
    db: D1,
    limit: u32,
    per: Per,
}

/// The table an exact limit counts in. It is the site's to make, in the migrations of the database the limit names
/// (`db/migrations/<BINDING>/`): put this statement in a new file there. One row per window and key that was used;
/// `key` holds the SHA-256 of the key, not the key (a key can be a user's ID, an IP address or an email address).
pub const LIMITS_TABLE_SQL: &str = "CREATE TABLE hermet_limits (
  period INTEGER NOT NULL,
  window INTEGER NOT NULL,
  key TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (period, window, key)
);
";

/// Takes one place in the window's row, in one statement. A row comes back when the call is within the limit. At the
/// limit the `WHERE` leaves the row as it is: nothing comes back and nothing is written, so calls past the limit do
/// not become writes. ?1 the window's length in seconds, ?2 the window's number, ?3 the key's hash, ?4 the limit.
pub const LIMITS_TAKE_SQL: &str =
    "INSERT INTO hermet_limits (period, window, key, count) VALUES (?1, ?2, ?3, 1) \
ON CONFLICT (period, window, key) DO UPDATE SET count = count + 1 WHERE count < ?4 RETURNING count";

/// Removes the rows of windows that are over, for one window length. ?1 the length in seconds, ?2 the oldest window
/// kept ([`ExactWindow::oldest_kept`]).
pub const LIMITS_SWEEP_SQL: &str = "DELETE FROM hermet_limits WHERE period = ?1 AND window < ?2";

/// Where a moment falls in an exact limit's windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactWindow {
    /// The window's length in seconds
    pub period: u64,
    /// The window's number: Unix seconds divided by the length
    pub window: u64,
    /// The seconds from the moment to the end of its window: the `Retry-After` of a refusal. At least 1
    pub seconds_left: u32,
}

impl ExactWindow {
    /// The window `now` (Unix seconds) is in.
    pub fn at(now: u64, per: Per) -> ExactWindow {
        let period = per.seconds();
        ExactWindow {
            period,
            window: now / period,
            seconds_left: (period - now % period) as u32,
        }
    }

    /// The oldest window whose rows are kept: the one before this window. A request that read the clock just before
    /// the window ended may take its place after the next one began; without that row it would start a new count in a
    /// window whose allowance was used.
    pub fn oldest_kept(&self) -> u64 {
        self.window.saturating_sub(1)
    }
}

/// The SHA-256 of the supplied key, in hex. Hermet qualifies exact keys by their source before hashing.
pub fn limit_key_hash(key: &str) -> String {
    hermet_syntax::hex(&hermet_syntax::sha256(key.as_bytes()))
}

#[derive(Clone, Copy)]
pub(crate) enum Source {
    Route,
    Login,
    Site,
}

impl Source {
    pub(crate) fn hash(self, key: &str) -> String {
        let prefix = match self {
            Self::Route => "route:",
            Self::Login => "login:",
            Self::Site => "site:",
        };
        limit_key_hash(&format!("{prefix}{key}"))
    }
}

impl Exact {
    /// The D1 database that holds the count.
    pub fn db(&self) -> D1 {
        self.db
    }

    /// How many calls pass in one window.
    pub fn limit(&self) -> u32 {
        self.limit
    }

    /// The window's length.
    pub fn per(&self) -> Per {
        self.per
    }

    /// One count per client: the user's ID when logged in, otherwise the connecting IP (`cf-connecting-ip`). Many
    /// people can share one IP, and a sender can change it: a number that must hold whatever the sender does is
    /// counted per route.
    pub fn per_client(self) -> Limit {
        Limit {
            counted: Counted::Exact(self),
            kept_for: LimitFor::Client,
            refuse: crate::runtime::REFUSE_BY_LIMIT,
        }
    }

    /// One count for the route, whoever sends. It holds what the route feeds (the owner's inbox) to the number; one
    /// sender who uses it up stops everyone until the window ends.
    pub fn per_route(self) -> Limit {
        Limit {
            counted: Counted::Exact(self),
            kept_for: LimitFor::Route,
            refuse: crate::runtime::REFUSE_BY_LIMIT,
        }
    }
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

    /// An exact limit, counted in the site's D1: at most `limit` calls in each window (`Per::Hour`: each hour of the
    /// clock). `db`: the typed constant of the D1 binding (`hermet::bindings!()`) or a plain name. The database needs
    /// the table [`LIMITS_TABLE_SQL`], made by the site's migrations.
    ///
    /// ```
    /// use hermet::{Limit, Per, D1};
    /// const DB: D1 = D1::binding("DB");
    /// let limit: Limit = Limit::exact(DB, 10, Per::Hour).per_route();
    /// ```
    ///
    /// Windows are fixed, so across the end of a window up to two windows' worth can pass in a short time: 10 just
    /// before the hour and 10 just after it. A refusal answers 429 with `Retry-After`, the seconds to the end of the
    /// window. If D1 fails, the request is refused with 503: letting it pass would do what the limit is there to stop.
    /// A `limit` of 0 refuses every call.
    pub fn exact(db: impl Into<D1>, limit: u32, per: Per) -> Exact {
        Exact {
            db: db.into(),
            limit,
            per,
        }
    }

    /// What counts.
    pub fn counted(&self) -> Counted {
        self.counted
    }

    /// What the count is kept for.
    pub fn kept_for(&self) -> LimitFor {
        self.kept_for
    }
}

impl Brake {
    /// One count per client: the user's ID when logged in, otherwise the connecting IP (`cf-connecting-ip`, which
    /// Cloudflare sets; no other header is read). Many people can share one IP, so this suits a loose brake and not a
    /// small number. Requests that carry no IP (`hermet dev`) share one count.
    pub fn per_client(self) -> Limit {
        Limit {
            counted: Counted::Brake(self.0),
            kept_for: LimitFor::Client,
            refuse: crate::runtime::REFUSE_BY_LIMIT,
        }
    }

    /// One count for the route, whoever sends. It protects what the route feeds; one sender who uses it up stops
    /// everyone until the period ends.
    pub fn per_route(self) -> Limit {
        Limit {
            counted: Counted::Brake(self.0),
            kept_for: LimitFor::Route,
            refuse: crate::runtime::REFUSE_BY_LIMIT,
        }
    }
}

/// The limits of one route as they are applied. Exact limits that would count in the same row (the same database, the
/// same window length, and both per client or both per route) become one limit with the smallest number, at the place
/// of the first: each request is counted once, and the strictest number holds. A brake is left as written.
pub fn combined_limits(limits: &[Limit]) -> Vec<Limit> {
    let mut out: Vec<Limit> = Vec::new();
    for limit in limits {
        if let Counted::Exact(new) = limit.counted {
            let same = out.iter_mut().find_map(|l| match &mut l.counted {
                Counted::Exact(e)
                    if l.kept_for == limit.kept_for
                        && e.db == new.db
                        && e.per.seconds() == new.per.seconds() =>
                {
                    Some(e)
                }
                _ => None,
            });
            if let Some(first) = same {
                first.limit = first.limit.min(new.limit);
                continue;
            }
        }
        out.push(*limit);
    }
    out
}

/// The key a declared limit counts under: the method and the route first, so that two routes that use one binding do not
/// share a count, then what the count is kept for. `user` is the logged-in user's ID and `ip` the
/// connecting IP; a client with neither is counted under one key.
pub fn limit_key(
    method: &str,
    route: &str,
    kept_for: LimitFor,
    user: Option<&str>,
    ip: Option<&str>,
) -> String {
    match (kept_for, user, ip) {
        (LimitFor::Route, _, _) => format!("{method} {route} route"),
        (LimitFor::Client, Some(user), _) => format!("{method} {route} user:{user}"),
        (LimitFor::Client, None, Some(ip)) => format!("{method} {route} ip:{ip}"),
        (LimitFor::Client, None, None) => format!("{method} {route} client:unknown"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_carries_the_route_and_what_it_is_kept_for() {
        const BRAKE: RateLimit = RateLimit::binding("BRAKE");
        let (client, route) = (
            Limit::brake(BRAKE).per_client(),
            Limit::brake("OTHER").per_route(),
        );
        assert_eq!(
            (client.counted(), client.kept_for()),
            (Counted::Brake(BRAKE), LimitFor::Client)
        );
        assert_eq!(
            (route.counted(), route.kept_for()),
            (Counted::Brake(RateLimit::binding("OTHER")), LimitFor::Route)
        );

        assert_eq!(
            limit_key(
                "POST",
                "/contact",
                LimitFor::Route,
                Some("u1"),
                Some("203.0.113.7")
            ),
            "POST /contact route"
        );
        // A logged-in user is counted as the user, whatever the IP
        assert_eq!(
            limit_key(
                "POST",
                "/contact",
                LimitFor::Client,
                Some("u1"),
                Some("203.0.113.7")
            ),
            "POST /contact user:u1"
        );
        assert_eq!(
            limit_key(
                "POST",
                "/contact",
                LimitFor::Client,
                None,
                Some("203.0.113.7")
            ),
            "POST /contact ip:203.0.113.7"
        );
        assert_eq!(
            limit_key("POST", "/contact", LimitFor::Client, None, None),
            "POST /contact client:unknown"
        );
        // Two routes, or two methods at one path, never share a key
        assert_ne!(
            limit_key("POST", "/a", LimitFor::Client, None, Some("203.0.113.7")),
            limit_key("POST", "/b", LimitFor::Client, None, Some("203.0.113.7"))
        );
        assert_ne!(
            limit_key("GET", "/a", LimitFor::Route, None, None),
            limit_key("POST", "/a", LimitFor::Route, None, None)
        );
        // A user whose ID looks like an IP is not counted with that IP
        assert_ne!(
            limit_key("POST", "/a", LimitFor::Client, Some("203.0.113.7"), None),
            limit_key("POST", "/a", LimitFor::Client, None, Some("203.0.113.7"))
        );
    }

    // The code a limit carries is no part of it: limits are equal, and are shown, by what counts and what it is kept for
    #[test]
    fn limits_are_compared_and_shown_by_what_the_site_wrote() {
        let brake = |name| Limit::brake(RateLimit::binding(name));
        assert_eq!(brake("A").per_client(), brake("A").per_client());
        assert_ne!(brake("A").per_client(), brake("B").per_client());
        assert_ne!(brake("A").per_client(), brake("A").per_route());
        let exact = |number, per| Limit::exact("DB", number, per).per_route();
        assert_eq!(exact(3, Per::Hour), exact(3, Per::Hour));
        assert_ne!(exact(3, Per::Hour), exact(4, Per::Hour));
        // The same window, written in another way, is not the same limit
        assert_ne!(exact(3, Per::Hour), exact(3, Per::Seconds(3600)));
        assert_ne!(exact(3, Per::Hour), brake("DB").per_route());
        assert_eq!(
            format!("{:?}", exact(3, Per::Hour)),
            format!(
                "Limit {{ counted: {:?}, kept_for: Route }}",
                Counted::Exact(Limit::exact("DB", 3, Per::Hour))
            )
        );
    }

    // Two exact limits of a route that share a row were each counted: with 3 and 9 an hour, the third request was
    // refused after two had reached the handler. They are one check, with the smaller number
    #[test]
    fn exact_counts_are_shared_only_within_a_source() {
        for key in ["one", "two:three", ""] {
            let site = Source::Site.hash(key);
            assert_eq!(site, Source::Site.hash(key));
            assert_ne!(site, Source::Route.hash(key));
            assert_ne!(site, Source::Login.hash(key));
            assert_ne!(Source::Route.hash(key), Source::Login.hash(key));
        }
    }

    #[test]
    fn exact_limits_of_a_route_that_share_a_count_are_one_check_with_the_smallest_number() {
        const DB: D1 = D1::binding("DB");
        const BRAKE: RateLimit = RateLimit::binding("BRAKE");
        let brake = Limit::brake(BRAKE).per_client();
        let limits = [
            brake,
            Limit::exact(DB, 9, Per::Hour).per_route(),
            brake,
            Limit::exact(DB, 3, Per::Seconds(3600)).per_route(),
            Limit::exact(DB, 9, Per::Hour).per_route(),
        ];
        assert_eq!(
            combined_limits(&limits),
            [brake, Limit::exact(DB, 3, Per::Hour).per_route(), brake]
        );
        // Not the same row: another window length, another database, per client and per route
        let apart = [
            Limit::exact(DB, 3, Per::Hour).per_route(),
            Limit::exact(DB, 9, Per::Day).per_route(),
            Limit::exact("OTHER", 9, Per::Hour).per_route(),
            Limit::exact(DB, 9, Per::Hour).per_client(),
        ];
        assert_eq!(combined_limits(&apart), apart);
        // With the statement of the count: three requests pass the combined check of 3, and each is counted once
        let combined = combined_limits(&[
            Limit::exact(DB, 3, Per::Hour).per_route(),
            Limit::exact(DB, 9, Per::Hour).per_route(),
        ]);
        let mut count = 0;
        let passed = (0..4).filter(|_| combined.iter().all(|l| matches!(l.counted(), Counted::Exact(e) if { let ok = count < e.limit(); count += ok as u32; ok }))).count();
        assert_eq!((passed, count), (3, 3));
    }

    #[test]
    fn an_exact_limit_names_its_database_its_number_and_its_window() {
        const DB: D1 = D1::binding("DB");
        let exact = Limit::exact(DB, 10, Per::Hour);
        assert_eq!(
            (exact.db().name(), exact.limit(), exact.per().seconds()),
            ("DB", 10, 3600)
        );
        assert_eq!(
            (exact.per_route().counted(), exact.per_route().kept_for()),
            (Counted::Exact(exact), LimitFor::Route)
        );
        assert_eq!(
            Limit::exact("OTHER", 1, Per::Day).per_client().kept_for(),
            LimitFor::Client
        );
        assert_eq!(
            (
                Per::Minute.seconds(),
                Per::Day.seconds(),
                Per::Seconds(90).seconds(),
                Per::Seconds(0).seconds()
            ),
            (60, 86400, 90, 1)
        );
    }

    #[test]
    fn the_window_of_a_moment_and_the_seconds_left_in_it() {
        let at = |now| ExactWindow::at(now, Per::Hour);
        assert_eq!((at(0).window, at(3599).window, at(3600).window), (0, 0, 1));
        assert_eq!(
            (
                at(0).seconds_left,
                at(1).seconds_left,
                at(3599).seconds_left,
                at(3600).seconds_left
            ),
            (3600, 3599, 1, 3600)
        );
        assert_eq!(at(7300).period, 3600);
        // A request that read the clock in the last second of a window still finds that window's row afterwards
        assert_eq!((at(2 * 3600).oldest_kept(), at(0).oldest_kept()), (1, 0));
        assert_eq!(
            ExactWindow::at(125, Per::Minute),
            ExactWindow {
                period: 60,
                window: 2,
                seconds_left: 55
            }
        );
    }

    #[test]
    fn the_statements_and_the_table_agree() {
        assert!(
            LIMITS_TABLE_SQL.contains("PRIMARY KEY (period, window, key)")
                && LIMITS_TAKE_SQL.contains("ON CONFLICT (period, window, key)")
        );
        assert!(LIMITS_TAKE_SQL.contains("WHERE count < ?4 RETURNING count"));
        assert!(LIMITS_SWEEP_SQL.contains("period = ?1 AND window < ?2"));
        // The key is stored as its hash: 64 hex digits, the same for the same key, and the key is not in it
        let hash = limit_key_hash("POST /contact ip:203.0.113.7");
        assert_eq!(
            (
                hash.len(),
                hash == limit_key_hash("POST /contact ip:203.0.113.7"),
                hash.contains("ip:")
            ),
            (64, true, false)
        );
        assert_ne!(hash, limit_key_hash("POST /contact ip:203.0.113.8"));
    }
}
