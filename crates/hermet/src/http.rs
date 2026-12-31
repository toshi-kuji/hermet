//! Small HTTP utilities for forms and APIs (plan chapter 12). They also run outside Workers, so they are tested natively.
//!
//! - Origin checks (CSRF protection)
//! - Parsing application/x-www-form-urlencoded
//! - Parsing Cookie and building Set-Cookie

/// Body size limit for forms and APIs (bytes).
pub const BODY_LIMIT: usize = 64 * 1024;

/// Whether the browser may be sent to `location` after a form submission (2026-11-20).
///
/// A same-site path (starting with `/`) is always allowed. An external URL only when its origin is in `allowed` (the normalized
/// `form_redirects` list from Cargo.toml, the same as the CSP `form-action`).
/// On refusal, only the destination origin is returned (the path and query may contain payment IDs and the like, so they are not logged).
pub fn form_redirect_check(location: &str, allowed: &[&str]) -> std::result::Result<(), String> {
    if crate::LocalUrl::new(location).is_some() {
        return Ok(());
    }
    let origin = url::Url::parse(location)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_else(|_| "null".to_string());
    if allowed.contains(&origin.as_str()) {
        Ok(())
    } else {
        Err(origin)
    }
}

/// Limits state-changing requests to those from the same origin (plan chapter 12).
///
/// The same approach as Go's `http.CrossOriginProtection`:
/// 1. GET, HEAD, and OPTIONS are not checked
/// 2. If `Sec-Fetch-Site` is present, only `same-origin` and `none` pass (`same-site` is refused too)
/// 3. Otherwise look at `Origin`, and pass if it equals our own origin
/// 4. If neither is present, pass (browsers always send one of them, so this is not CSRF)
///
/// Headers starting with `Sec-` cannot be set or changed by page JavaScript.
pub fn origin_allowed(
    method: &str,
    sec_fetch_site: Option<&str>,
    origin: Option<&str>,
    self_origin: &str,
) -> bool {
    if matches!(
        method.to_ascii_uppercase().as_str(),
        "GET" | "HEAD" | "OPTIONS"
    ) {
        return true;
    }
    same_origin_request(sec_fetch_site, origin, self_origin)
}

/// Whether the request comes from the same origin (steps 2–4 of `origin_allowed`; the method is not checked).
/// GET APIs (`Api::get`; plan 12.1, stage 1 of D32) use this to restrict to the same site.
/// `Sec-Fetch-Site: none` (typed in the address bar, opened from a bookmark) is opened by the user themselves, so it passes.
pub fn same_origin_request(
    sec_fetch_site: Option<&str>,
    origin: Option<&str>,
    self_origin: &str,
) -> bool {
    if let Some(site) = sec_fetch_site {
        return matches!(
            site.trim().to_ascii_lowercase().as_str(),
            "same-origin" | "none"
        );
    }
    match origin {
        Some(origin) => origin.trim().eq_ignore_ascii_case(self_origin),
        None => true,
    }
}

/// Whether a WebSocket handshake comes from a page of the site itself.
///
/// The handshake is a GET that carries the visitor's cookies, and a browser lets a page of any site open a WebSocket to
/// any host, so the handshake is checked as a state-changing request is. One condition is the handshake's own: **it
/// must carry an `Origin`, and the `Origin` must be the site's**. Forms and APIs let a request with neither header
/// pass ([`same_origin_request`]); a handshake with no `Origin` is refused, and so is `Origin: null`.
///
/// A browser may send no `Sec-Fetch-Site` with a handshake (Chromium 158 sends none): the `Origin` then decides. Where
/// one is sent, it has to agree, as for a form.
pub fn websocket_origin_allowed(
    sec_fetch_site: Option<&str>,
    origin: Option<&str>,
    self_origin: &str,
) -> bool {
    let Some(origin) = origin else { return false };
    origin.trim().eq_ignore_ascii_case(self_origin)
        && same_origin_request(sec_fetch_site, Some(origin), self_origin)
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodes `%XX` and `+`. `None` if the result is not valid UTF-8.
fn form_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                out.push(hex_value(b[i + 1])? << 4 | hex_value(b[i + 2])?);
                i += 2;
            }
            b'%' => return None,
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Form values. Built from an `application/x-www-form-urlencoded` body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormData(Vec<(String, String)>);

impl FormData {
    /// Parses the body. `None` if it is broken (becomes a 400).
    pub fn parse(body: &str) -> Option<FormData> {
        let mut pairs = Vec::new();
        for pair in body.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            pairs.push((form_decode(k)?, form_decode(v)?));
        }
        Some(FormData(pairs))
    }

    /// The values of a form that did not come as one string (`Form::upload`)
    pub(crate) fn from_pairs(pairs: Vec<(String, String)>) -> FormData {
        FormData(pairs)
    }

    /// The first value.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Every pair, in the order sent
    pub(crate) fn pairs(&self) -> &[(String, String)] {
        &self.0
    }

    /// The value of the field that names the language of the page the form was sent from (`hermet-lang`, which
    /// `{hermet:lang-field}` writes), taken out of the values: `None` unless it is there once and not empty. Every pair
    /// of that name is taken out either way. `FormData::get` and `FormInput` are not used for it: they read the first
    /// of two values, and a field sent twice is refused here.
    #[cfg(feature = "locales")]
    pub(crate) fn take_lang_field(&mut self) -> Option<String> {
        let mut found = Vec::new();
        self.0.retain_mut(|(name, value)| {
            let field = name == hermet_syntax::LANG_FIELD;
            if field {
                found.push(std::mem::take(value));
            }
            !field
        });
        match <[String; 1]>::try_from(found) {
            Ok([value]) if !value.is_empty() => Some(value),
            _ => None,
        }
    }
}

/// A page's query longer than this is not read for its Server Islands: they get no values (plan 7.2)
pub const ISLAND_QUERY_MAX: usize = 8192;
/// A value longer than this (decoded, in bytes) is dropped, not cut: a search or a filter never runs on half a value
pub const ISLAND_QUERY_VALUE_MAX: usize = 2048;

/// The part of a page's query that one Server Island declared (`with query("sort", "page")` in the template's
/// `islands { … }`): only the declared names, read pair by pair. The value of a pair that is not declared is never decoded
/// (its name is, only when it holds `%` or `+`, to see whether it is a declared one), so a broken one elsewhere in the
/// query (`utm_x=%zz`) changes nothing; a declared pair that is broken (bad `%xx`, not UTF-8) or whose value is too long
/// has no value. Nothing here is an error: an Island is a part of a page, and the page still opens.
///
/// The first pair of a name decides, as `URLSearchParams.get` and [`FormData::get`] read it: if that first one is broken
/// or too long the name has no value, and a later pair of the same name does not stand in for it.
pub fn island_query(raw: &str, declared: &[&str]) -> FormData {
    let mut pairs = Vec::new();
    // The declared names met so far, with or without a usable value
    let mut seen: Vec<&str> = Vec::new();
    if raw.len() > ISLAND_QUERY_MAX {
        return FormData(pairs);
    }
    for pair in raw.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        // A name written plainly is compared as it is; one with % or + is decoded first
        let decoded;
        let name = if k.contains(['%', '+']) {
            let Some(d) = form_decode(k) else { continue };
            decoded = d;
            decoded.as_str()
        } else {
            k
        };
        let Some(&name) = declared.iter().find(|d| **d == name) else {
            continue;
        };
        if seen.contains(&name) {
            continue;
        }
        seen.push(name);
        match form_decode(v) {
            Some(value) if value.len() <= ISLAND_QUERY_VALUE_MAX => {
                pairs.push((name.to_string(), value))
            }
            _ => {}
        }
    }
    FormData(pairs)
}

/// `Allow` for a 405. `GET, HEAD` if a route answers GET at that path (a page, a GET API),
/// `POST` if a route accepts POST there (a form, a POST API, a webhook). Both if the same path has a page and a form (`/login` etc.)
/// (fixed 2026-11-20 after review. Before, a PUT and the like to a form or a POST API got no `Allow`).
pub fn allow_header(get: bool, post: bool) -> &'static str {
    match (get, post) {
        (true, true) => "GET, HEAD, POST",
        (true, false) => "GET, HEAD",
        _ => "POST",
    }
}

/// Gets the value of a named cookie from the Cookie header.
pub fn cookie_value<'a>(cookie_header: &'a str, name: &str) -> Option<&'a str> {
    // Only space and tab are HTTP optional whitespace. Trimming Unicode whitespace
    // could turn a different cookie name into the session cookie's name.
    const OWS: [char; 2] = [' ', '\t'];
    cookie_header
        .split(';')
        .filter_map(|pair| pair.trim_start_matches(OWS).split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.trim_matches(OWS))
}

/// Set-Cookie. Defaults to `Path=/; HttpOnly; Secure; SameSite=Lax`.
///
/// `{:?}` does not print the value (the session cookie's is the session's ID), so a debug line in a log does not
/// hold it. The value is in [`Cookie::header_value`].
#[derive(Clone, PartialEq, Eq)]
pub struct Cookie {
    name: String,
    value: String,
    max_age: Option<u32>,
}

impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // An empty value (the cookie that deletes one) says nothing, and is told from one that has a value
        let value = if self.value.is_empty() { "" } else { NOT_SHOWN };
        f.debug_struct("Cookie")
            .field("name", &self.name)
            .field("value", &value)
            .field("max_age", &self.max_age)
            .finish()
    }
}

/// What `{:?}` prints in place of a value that must not reach a log (a cookie's value, a login code, its email).
pub(crate) const NOT_SHOWN: &str = "(not shown)";

impl Cookie {
    /// The name and value may contain only characters that can be written in a cookie as is (RFC 6265). Otherwise `None`.
    pub fn new(name: &str, value: &str) -> Option<Cookie> {
        let name_ok = !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c));
        let value_ok = value.bytes().all(|c| {
            c == 0x21
                || (0x23..=0x2b).contains(&c)
                || (0x2d..=0x3a).contains(&c)
                || (0x3c..=0x5b).contains(&c)
                || (0x5d..=0x7e).contains(&c)
        });
        (name_ok && value_ok).then(|| Cookie {
            name: name.to_string(),
            value: value.to_string(),
            max_age: None,
        })
    }

    pub fn max_age(mut self, seconds: u32) -> Self {
        self.max_age = Some(seconds);
        self
    }

    pub fn header_value(&self) -> String {
        let mut s = format!(
            "{}={}; Path=/; HttpOnly; Secure; SameSite=Lax",
            self.name, self.value
        );
        if let Some(age) = self.max_age {
            s.push_str(&format!("; Max-Age={age}"));
        }
        s
    }
}

/// Whether an error text of a storage binding says the request was refused for its rate (HTTP 429): the words
/// `Too Many Requests`, or `429` where a status is written (`KV PUT failed: 429 …`, `status 429`, `HTTP 429`) and
/// nothing but the status (no letter or digit joins it). The digits anywhere else are something else: part of a request
/// ID (`ray a429beef`), a size (`wrote 429 bytes`), a time.
pub fn names_status_429(message: &str) -> bool {
    if message.contains("Too Many Requests") {
        return true;
    }
    let b = message.as_bytes();
    message.match_indices("429").any(|(at, _)| {
        let alone = !b.get(at + 3).is_some_and(|c| c.is_ascii_alphanumeric());
        let as_status = ["failed: ", "status ", "status: ", "HTTP "]
            .iter()
            .any(|lead| message[..at].ends_with(lead));
        alone && as_status
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_rate_limit_is_told_from_other_numbers() {
        for yes in [
            "KV PUT failed: 429 Too Many Requests",
            "KV PUT failed: 429",
            "status 429",
            "status: 429.",
            "HTTP 429",
            "Too Many Requests",
        ] {
            assert!(super::names_status_429(yes), "{yes}");
        }
        for no in [
            "KV PUT failed: 500 Internal Server Error (ray 8a1429f3c)",
            "KV GET failed: 500 Internal Server Error (ray 8a429f3c)",
            "KV PUT failed: 500 Internal Server Error (ray a429beef)",
            "wrote 429 bytes",
            "wrote 14290 bytes",
            "at 1733004291",
            "status 4290",
            "failed: 429ms",
            "429",
            "500",
        ] {
            assert!(!super::names_status_429(no), "{no}");
        }
    }

    /// Form redirects to external sites: only declared origins. Even if the destination URL is written differently (uppercase, :443, path and query), origins are compared
    #[test]
    fn form_redirect_origins() {
        use super::form_redirect_check as check;
        let allowed = ["https://pay.example.com", "https://auth.example.com:8443"];
        assert_eq!(check("/thanks?id=1", &allowed), Ok(()));
        assert_eq!(check("/", &[]), Ok(()));
        assert_eq!(
            check("https://pay.example.com/checkout?session=secret", &allowed),
            Ok(())
        );
        assert_eq!(check("https://PAY.example.com:443/c", &allowed), Ok(()));
        assert_eq!(
            check("https://auth.example.com:8443/login", &allowed),
            Ok(())
        );
        // Only the origin is logged (not the path and query)
        assert_eq!(
            check("https://evil.example/steal?session=secret", &allowed),
            Err("https://evil.example".to_string())
        );
        assert_eq!(
            check("https://auth.example.com/login", &allowed),
            Err("https://auth.example.com".to_string())
        );
        assert_eq!(
            check("http://pay.example.com/c", &allowed),
            Err("http://pay.example.com".to_string())
        );
        assert_eq!(
            check("https://pay.example.com.evil.example/", &allowed),
            Err("https://pay.example.com.evil.example".to_string())
        );
        assert_eq!(
            check("//pay.example.com/c", &allowed),
            Err("null".to_string())
        );
        assert_eq!(
            check("https://pay.example.com/c", &[]),
            Err("https://pay.example.com".to_string())
        );
        // The form normalized by the build is the same as the url crate's origin form (matching does not drift)
        for origin in [
            "https://pay.example.com",
            "https://auth.example.com:8443",
            "https://xn--n8j502mt1b.example",
        ] {
            assert_eq!(
                url::Url::parse(origin)
                    .unwrap()
                    .origin()
                    .ascii_serialization(),
                origin
            );
        }
        // A destination with a Japanese domain is matched against the declaration as the build rewrote it (xn--)
        assert_eq!(
            check(
                "https://支払い.example/c?id=1",
                &["https://xn--n8j502mt1b.example"]
            ),
            Ok(())
        );
        // Hexadecimal IPv4 is read as 127.0.0.1, per the URL standard (the build refuses IP address declarations like this)
        assert_eq!(
            check("https://0x7f.0x1/", &allowed),
            Err("https://127.0.0.1".to_string())
        );
    }

    #[test]
    fn allow_for_405() {
        assert_eq!(super::allow_header(true, true), "GET, HEAD, POST");
        assert_eq!(super::allow_header(true, false), "GET, HEAD");
        assert_eq!(super::allow_header(false, true), "POST");
    }

    use super::*;

    #[test]
    fn an_islands_query_is_its_declared_names_read_pair_by_pair() {
        let q = island_query("sort=oldest&page=2&utm_source=mail", &["sort", "page"]);
        assert_eq!(
            (q.get("sort"), q.get("page"), q.get("utm_source")),
            (Some("oldest"), Some("2"), None)
        );
        // A broken pair that was not declared does not cost the declared ones (FormData::parse would refuse it all)
        assert_eq!(FormData::parse("sort=oldest&utm_x=%zz"), None);
        assert_eq!(
            island_query("sort=oldest&utm_x=%zz", &["sort"]).get("sort"),
            Some("oldest")
        );
        // A declared pair that is broken, or not UTF-8, is dropped alone
        let q = island_query("sort=%zz&page=3&q=%ff", &["sort", "page", "q"]);
        assert_eq!(
            (q.get("sort"), q.get("page"), q.get("q")),
            (None, Some("3"), None)
        );
        // The first value of a name wins; + and %20 are spaces; a name without = has an empty value
        assert_eq!(
            island_query("sort=a&sort=b", &["sort"]).get("sort"),
            Some("a")
        );
        assert_eq!(
            island_query("q=cache+purge&r=a%20b&flag", &["q", "r", "flag"]),
            FormData(vec![
                ("q".into(), "cache purge".into()),
                ("r".into(), "a b".into()),
                ("flag".into(), String::new())
            ])
        );
        // The first pair of a name decides even when it is broken or too long: the second does not stand in for it
        assert_eq!(
            island_query("sort=%zz&sort=oldest", &["sort"]).get("sort"),
            None
        );
        let long = "x".repeat(ISLAND_QUERY_VALUE_MAX + 1);
        let q = island_query(&format!("q={long}&q=other&page=2"), &["q", "page"]);
        assert_eq!((q.get("q"), q.get("page")), (None, Some("2")));
        // An encoded name is the same name
        assert_eq!(island_query("%73ort=x", &["sort"]).get("sort"), Some("x"));
        // Nothing declared, nothing passed
        assert_eq!(island_query("sort=a", &[]), FormData::default());
    }

    #[test]
    fn a_long_value_is_dropped_not_cut_and_a_long_query_is_not_read() {
        let at = "x".repeat(ISLAND_QUERY_VALUE_MAX);
        let over = "x".repeat(ISLAND_QUERY_VALUE_MAX + 1);
        assert_eq!(
            island_query(&format!("q={at}"), &["q"]).get("q"),
            Some(at.as_str())
        );
        let q = island_query(&format!("q={over}&page=2"), &["q", "page"]);
        assert_eq!((q.get("q"), q.get("page")), (None, Some("2")));
        // Counted after decoding, in bytes
        let multi = "%E3%81%82".repeat(ISLAND_QUERY_VALUE_MAX / 3 + 1);
        assert_eq!(island_query(&format!("q={multi}"), &["q"]).get("q"), None);
        // The whole query over the limit: no values at all
        let filler = format!("page=2&pad={}", "y".repeat(ISLAND_QUERY_MAX));
        assert_eq!(island_query(&filler, &["page"]), FormData::default());
        let fits = format!("page=2&pad={}", "y".repeat(ISLAND_QUERY_MAX - 11));
        assert_eq!(fits.len(), ISLAND_QUERY_MAX);
        assert_eq!(island_query(&fits, &["page"]).get("page"), Some("2"));
    }

    const ME: &str = "https://shop.example";

    #[test]
    fn origin_table() {
        // (method, Sec-Fetch-Site, Origin, passes?)
        let cases: &[(&str, Option<&str>, Option<&str>, bool)] = &[
            (
                "GET",
                Some("cross-site"),
                Some("https://evil.example"),
                true,
            ),
            ("HEAD", Some("cross-site"), None, true),
            ("OPTIONS", Some("cross-site"), None, true),
            ("POST", Some("same-origin"), None, true),
            ("POST", Some("none"), None, true),
            ("POST", Some("same-site"), Some(ME), false),
            ("POST", Some("cross-site"), Some(ME), false),
            ("POST", Some("Same-Origin"), None, true),
            ("POST", Some("garbage"), None, false),
            ("POST", None, Some(ME), true),
            ("POST", None, Some("https://SHOP.example"), true),
            ("POST", None, Some("https://evil.example"), false),
            ("POST", None, Some("null"), false),
            ("POST", None, Some("http://shop.example"), false),
            ("POST", None, None, true),
            ("DELETE", Some("cross-site"), None, false),
            ("put", None, Some("https://evil.example"), false),
        ];
        for &(method, site, origin, want) in cases {
            assert_eq!(
                origin_allowed(method, site, origin, ME),
                want,
                "{method} {site:?} {origin:?}"
            );
        }
    }

    #[test]
    fn same_origin_ignores_method() {
        // (Sec-Fetch-Site, Origin, passes?). Used for GET APIs
        for &(site, origin, want) in &[
            (Some("same-origin"), None, true),
            (Some("none"), None, true),
            (Some("same-site"), Some(ME), false),
            (Some("cross-site"), Some("https://evil.example"), false),
            (None, Some(ME), true),
            (None, Some("https://evil.example"), false),
            (None, Some("null"), false),
            (None, None, true),
        ] {
            assert_eq!(
                same_origin_request(site, origin, ME),
                want,
                "{site:?} {origin:?}"
            );
        }
    }

    #[test]
    fn a_websocket_handshake_needs_the_sites_origin() {
        // (Sec-Fetch-Site, Origin, passes?)
        for &(site, origin, want) in &[
            // What Chromium sends: an Origin and no Sec-Fetch-Site
            (None, Some(ME), true),
            (None, Some("https://SHOP.example"), true),
            (None, Some("https://evil.example"), false),
            (None, Some("http://shop.example"), false),
            (None, Some("https://shop.example:8443"), false),
            // What a form lets pass and a handshake does not: no Origin
            (None, None, false),
            (Some("same-origin"), None, false),
            (Some("none"), None, false),
            (None, Some("null"), false),
            (None, Some(""), false),
            // A Sec-Fetch-Site that is sent has to agree
            (Some("same-origin"), Some(ME), true),
            (Some("same-site"), Some(ME), false),
            (Some("cross-site"), Some(ME), false),
            (Some("cross-site"), Some("https://evil.example"), false),
        ] {
            assert_eq!(
                websocket_origin_allowed(site, origin, ME),
                want,
                "{site:?} {origin:?}"
            );
        }
    }

    #[test]
    fn form_parsing() {
        let f = FormData::parse("product_id=12&note=a+b%26c&empty=&flag&jp=%E3%81%82").unwrap();
        assert_eq!(f.get("product_id"), Some("12"));
        assert_eq!(f.get("note"), Some("a b&c"));
        assert_eq!(f.get("empty"), Some(""));
        assert_eq!(f.get("flag"), Some(""));
        assert_eq!(f.get("jp"), Some("あ"));
        assert_eq!(f.get("missing"), None);
        for bad in ["a=%", "a=%4", "a=%zz", "a=%FF"] {
            assert!(FormData::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(FormData::parse("").unwrap(), FormData::default());
    }

    #[test]
    fn cookies() {
        assert_eq!(
            cookie_value("a=1; demo_cart=1.2 ; b=3", "demo_cart"),
            Some("1.2")
        );
        assert_eq!(cookie_value("a=1", "demo_cart"), None);
        assert_eq!(
            Cookie::new("demo_cart", "1.2.1")
                .unwrap()
                .max_age(86400)
                .header_value(),
            "demo_cart=1.2.1; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=86400"
        );
        for (name, value) in [
            ("", "x"),
            ("a b", "x"),
            ("a", "x;y"),
            ("a", "x y"),
            ("a", "\"x\""),
            ("a", "あ"),
        ] {
            assert!(Cookie::new(name, value).is_none(), "{name:?} {value:?}");
        }
    }

    #[test]
    fn cookie_names_are_compared_after_http_whitespace_only() {
        assert_eq!(cookie_value("a=1;\t cart=2\t ; b=3", "cart"), Some("2"));
        assert_eq!(cookie_value("\u{2000}cart=1", "cart"), None);
        assert_eq!(cookie_value("a=1; \u{a0}cart=2; cart=3", "cart"), Some("3"));
        assert_eq!(cookie_value("cart=1; cart=2", "cart"), Some("1"));
    }

    #[test]
    fn cookie_values_keep_non_http_whitespace() {
        assert_eq!(
            cookie_value("cart= \t\u{a0}2\u{2000} ", "cart"),
            Some("\u{a0}2\u{2000}")
        );
    }

    #[test]
    fn debug_does_not_print_a_cookie_s_value() {
        let cookie = Cookie::new("__Host-hermet-session", "ab12cd34.BAAAAAAAAAAAAAAAAAAAAA")
            .unwrap()
            .max_age(3600);
        let shown = format!("{cookie:?} {:#?} {:?}", cookie, Some(&cookie));
        assert!(
            !shown.contains("BAAAAAAAAAAAAAAAAAAAAA") && !shown.contains("ab12cd34"),
            "{shown}"
        );
        assert_eq!(
            format!("{cookie:?}"),
            r#"Cookie { name: "__Host-hermet-session", value: "(not shown)", max_age: Some(3600) }"#
        );
        // The cookie that deletes one has no value to hide, and is told from one that has
        assert_eq!(
            format!(
                "{:?}",
                Cookie::new("__Host-hermet-session", "").unwrap().max_age(0)
            ),
            r#"Cookie { name: "__Host-hermet-session", value: "", max_age: Some(0) }"#
        );
        // The header is unchanged
        assert_eq!(cookie.header_value(), "__Host-hermet-session=ab12cd34.BAAAAAAAAAAAAAAAAAAAAA; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=3600");
    }
}
