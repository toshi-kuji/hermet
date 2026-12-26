//! Who Cloudflare Access authenticated for a request (#136), apart from [`Member`](crate::Member) and
//! [`Session`](crate::Session).
//!
//! Access puts a signed token (a JWT) in the header `Cf-Access-Jwt-Assertion` of each request it lets through. A request
//! can reach a Worker by another way than the one Access guards (its `workers.dev` address, a preview URL), so nothing is
//! taken from a header until the signature is checked against the team's keys.
//!
//! The check has two parts: [`header`] and [`claims`] are what the token says (plain Rust, tested here), and `check` is
//! the signature (Web Crypto) and the team's keys (`examples/access-checks` tests both in a running Worker).

#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

/// An application of Cloudflare Access whose people the site lets in: the team, and the application's Audience tag (AUD).
/// Both are in the Cloudflare dashboard, and neither is a secret.
///
/// ```
/// use hermet::AccessApp;
/// // <team>.cloudflareaccess.com, and the application's AUD tag
/// const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
/// ```
///
/// Hermet refers to an application that exists: it makes none in Cloudflare. A `const` whose team or tag has another form
/// does not compile:
///
/// ```compile_fail,E0080
/// const STAFF: hermet::AccessApp = hermet::AccessApp::new("bookstore.cloudflareaccess.com", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
/// let _ = STAFF;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessApp {
    pub(crate) team: &'static str,
    pub(crate) aud: &'static str,
}

impl AccessApp {
    /// `team` is the part before `.cloudflareaccess.com`, and `aud` the application's Audience tag (64 hexadecimal digits).
    pub const fn new(team: &'static str, aud: &'static str) -> Self {
        let t = team.as_bytes();
        assert!(!t.is_empty(), "the team name is empty");
        let mut i = 0;
        while i < t.len() {
            assert!(t[i].is_ascii_lowercase() || t[i].is_ascii_digit() || t[i] == b'-', "the team name is the part before .cloudflareaccess.com");
            i += 1;
        }
        let a = aud.as_bytes();
        assert!(a.len() == 64, "the AUD tag is 64 hexadecimal digits");
        let mut i = 0;
        while i < a.len() {
            assert!(a[i].is_ascii_digit() || (a[i] >= b'a' && a[i] <= b'f'), "the AUD tag is 64 hexadecimal digits");
            i += 1;
        }
        AccessApp { team, aud }
    }

    /// Who signs the application's tokens (`iss`), which is also where the team's keys are.
    pub(crate) fn issuer(&self) -> String {
        format!("https://{}.cloudflareaccess.com", self.team)
    }
}

/// The person Cloudflare Access authenticated for this request (`ctx.identity()`): in the handler of an API or a form at
/// [`cloudflare_access`](crate::cloudflare_access), and in a Server Island of a page with
/// [`cloudflare_access`](crate::Page::cloudflare_access).
///
/// It is not a [`Member`](crate::Member) of the site, and no [`Session`](crate::Session) comes with it: the same email
/// address in both is no link between them. What the person may do is the site's to decide, from
/// [`subject`](AccessIdentity::subject) or [`email`](AccessIdentity::email).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessIdentity {
    subject: String,
    email: String,
}

impl AccessIdentity {
    /// The person's ID in the Access team (`sub`). Keep this one to know the same person again: an email address can
    /// change, or go to someone else.
    pub fn subject(&self) -> &str {
        &self.subject
    }
    /// The email address the person logged in to Access with, as the identity provider gave it.
    pub fn email(&self) -> &str {
        &self.email
    }
}

/// Why a request has no identity. For the log: a visitor is told nothing of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoIdentity {
    Missing,
    Malformed,
    Algorithm,
    Issuer,
    Audience,
    Time,
    Kind,
    /// A service token's: a program, not a person
    Service,
    /// No subject or no email address
    NotAPerson,
    /// The signature is another key's, or no key of the team has the token's `kid`
    Signature,
    /// The team's keys cannot be read, so nothing can be said of the token: 503, not 403
    Keys,
}

/// Seconds the two clocks may differ by.
const SKEW: u64 = 60;

/// Splits the token and reads the `kid`. Only RS256 is accepted, whatever the token says.
pub(crate) fn header(token: &str) -> Result<(String, [&str; 3]), NoIdentity> {
    let mut parts = token.split('.');
    let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(NoIdentity::Malformed) };
    let head = object(h)?;
    if head.get("alg").and_then(|v| v.as_str()) != Some("RS256") || head.get("crit").is_some() {
        return Err(NoIdentity::Algorithm);
    }
    match head.get("kid").and_then(|v| v.as_str()) {
        Some(kid) if !kid.is_empty() => Ok((kid.to_string(), [h, p, s])),
        _ => Err(NoIdentity::Malformed),
    }
}

fn object(part: &str) -> Result<serde_json::Map<String, serde_json::Value>, NoIdentity> {
    base64url(part).and_then(|b| serde_json::from_slice(&b).ok()).ok_or(NoIdentity::Malformed)
}

/// What a token whose signature is good says of who asks.
pub(crate) fn claims(payload: &str, issuer: &str, aud: &str, now: u64) -> Result<AccessIdentity, NoIdentity> {
    let c = object(payload)?;
    let text = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or_default();
    if text("iss") != issuer {
        return Err(NoIdentity::Issuer);
    }
    let ours = match c.get("aud") {
        Some(serde_json::Value::String(a)) => a == aud,
        Some(serde_json::Value::Array(list)) => list.iter().any(|a| a.as_str() == Some(aud)),
        _ => false,
    };
    if !ours {
        return Err(NoIdentity::Audience);
    }
    let at = |k: &str| c.get(k).and_then(|v| v.as_u64());
    let Some(exp) = at("exp") else { return Err(NoIdentity::Time) };
    let not_yet = |k: &str| c.contains_key(k) && !at(k).is_some_and(|t| t <= now + SKEW);
    if exp <= now || not_yet("nbf") || not_yet("iat") {
        return Err(NoIdentity::Time);
    }
    if text("type") != "app" {
        return Err(NoIdentity::Kind);
    }
    if c.contains_key("common_name") || c.contains_key("service_token_id") || c.get("service_token_status").is_some_and(|v| v != &serde_json::Value::Bool(false)) {
        return Err(NoIdentity::Service);
    }
    let (subject, email) = (text("sub"), text("email"));
    if subject.trim().is_empty() || email.trim().is_empty() {
        return Err(NoIdentity::NotAPerson);
    }
    Ok(AccessIdentity { subject: subject.into(), email: email.into() })
}

/// base64url without padding, and nothing else.
pub(crate) fn base64url(s: &str) -> Option<Vec<u8>> {
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6 | v as u32) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// How long a list of keys is used. A key the team takes away is refused after this at the latest.
const FRESH_SECS: u64 = 600;
/// How long after a list was read a `kid` it does not have is refused without asking again, so that tokens with
/// made-up keys do not become a request each.
const COOLDOWN_SECS: u64 = 30;
/// Header carrying the Unix timestamp (seconds) when a cached JWKS response was fetched from origin.
const FETCHED_AT_HEADER: &str = "x-hermet-fetched-at";

/// Parses the `x-hermet-fetched-at` header value as a Unix timestamp in seconds.
fn parse_fetched_at(value: Option<&str>) -> Option<u64> {
    value?.trim().parse::<u64>().ok()
}

/// Whether a JWKS fetched at `fetched_at` is still within [`FRESH_SECS`] at `now`.
fn is_fresh(fetched_at: u64, now: u64) -> bool {
    now.saturating_sub(fetched_at) < FRESH_SECS
}

/// Whether a JWKS fetched at `fetched_at` is still within [`COOLDOWN_SECS`] at `now`.
fn in_cooldown(fetched_at: u64, now: u64) -> bool {
    now.saturating_sub(fetched_at) < COOLDOWN_SECS
}

/// Whether a parsed JWKS JSON document contains an eligible RSA/RS256 key with the given `kid`.
fn jwks_has_kid(body: &serde_json::Value, kid: &str) -> bool {
    body.get("keys").and_then(|k| k.as_array()).is_some_and(|keys| {
        keys.iter().any(|k| {
            let f = |n: &str| k.get(n).and_then(|v| v.as_str()).unwrap_or_default();
            f("kty") == "RSA" && f("kid") == kid && matches!(f("alg"), "RS256" | "")
        })
    })
}

/// Whether a cached JWKS fetched at `fetched_at` may be used for `kid` at `now` without refetching from origin.
fn can_use_cached_jwks(fetched_at: u64, now: u64, has_kid: bool) -> bool {
    is_fresh(fetched_at, now) && (has_kid || in_cooldown(fetched_at, now))
}

/// Whether `key()` should bypass the edge cache read based on the isolate's cached state:
/// `None` (cold isolate) or `Some((at, has_kid))`.
fn should_bypass_edge_cache(isolate_cached: Option<(u64, bool)>, now: u64) -> bool {
    matches!(isolate_cached, Some((at, false)) if !in_cooldown(at, now))
}

#[cfg(target_arch = "wasm32")]
mod check {
    use super::*;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use worker::js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};

    /// How long the team's keys may take to arrive, in milliseconds.
    const TIMEOUT_MS: u32 = 3000;

    /// A team's keys, as they were read at `at`.
    struct Keys {
        issuer: String,
        at: u64,
        keys: Vec<(String, JsValue)>,
    }

    thread_local! {
        static KEYS: std::cell::RefCell<Vec<Keys>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn obj(fields: &[(&str, JsValue)]) -> JsValue {
        let o = Object::new();
        for (k, v) in fields {
            let _ = Reflect::set(&o, &(*k).into(), v);
        }
        o.into()
    }

    fn subtle_method(name: &str) -> Result<(JsValue, Function), JsValue> {
        let crypto = Reflect::get(&worker::js_sys::global(), &"crypto".into())?;
        let subtle = Reflect::get(&crypto, &"subtle".into())?;
        let f = Reflect::get(&subtle, &name.into())?.dyn_into::<Function>()?;
        Ok((subtle, f))
    }

    async fn subtle(name: &str, args: &Array) -> Result<JsValue, JsValue> {
        let (subtle, f) = subtle_method(name)?;
        JsFuture::from(f.apply(&subtle, args)?.dyn_into::<Promise>()?).await
    }

    async fn import_keys(issuer: &str, body: &serde_json::Value) -> Result<Vec<(String, JsValue)>, JsValue> {
        let (subtle, import_key) = subtle_method("importKey")?;
        let alg = obj(&[("name", "RSASSA-PKCS1-v1_5".into()), ("hash", "SHA-256".into())]);
        let format: JsValue = "jwk".into();
        let usages = Array::of1(&"verify".into());
        let mut pending = Vec::new();
        for k in body.get("keys").and_then(|k| k.as_array()).into_iter().flatten() {
            let f = |n: &str| k.get(n).and_then(|v| v.as_str()).unwrap_or_default();
            if f("kty") != "RSA" || f("kid").is_empty() || !matches!(f("alg"), "RS256" | "") {
                continue;
            }
            let kid = f("kid").to_string();
            let jwk = obj(&[("kty", "RSA".into()), ("alg", "RS256".into()), ("n", f("n").into()), ("e", f("e").into())]);
            let args = Array::of5(&format, &jwk, &alg, &false.into(), &usages);
            // One key that cannot be read does not take the others with it: a token of that key alone is refused
            match import_key.apply(&subtle, &args).and_then(|p| p.dyn_into::<Promise>()) {
                Ok(promise) => pending.push((kid, JsFuture::from(promise))),
                Err(e) => worker::console_error!("the key {kid} of {issuer} cannot be read: {e:?}"),
            }
        }
        let results = futures_util::future::join_all(pending.into_iter().map(|(kid, fut)| async move { (kid, fut.await) })).await;
        let mut out = Vec::with_capacity(results.len());
        for (kid, res) in results {
            match res {
                Ok(key) => out.push((kid, key)),
                Err(e) => worker::console_error!("the key {kid} of {issuer} cannot be read: {e:?}"),
            }
        }
        Ok(out)
    }

    async fn fetch_keys(issuer: &str, kid: &str, now: u64, bypass_cache: bool) -> Result<(Vec<(String, JsValue)>, u64), JsValue> {
        let url = format!("{issuer}/cdn-cgi/access/certs");
        let cache = worker::Cache::default();
        if !bypass_cache {
            if let Ok(Some(mut cached_res)) = cache.get(&url, false).await {
                if cached_res.status_code() == 200 {
                    let fetched_at = parse_fetched_at(cached_res.headers().get(FETCHED_AT_HEADER).ok().flatten().as_deref());
                    if let Some(fetched_at) = fetched_at.filter(|&at| is_fresh(at, now)) {
                        if let Ok(body) = cached_res.json::<serde_json::Value>().await {
                            if can_use_cached_jwks(fetched_at, now, jwks_has_kid(&body, kid)) {
                                return Ok((import_keys(issuer, &body).await?, fetched_at));
                            }
                        }
                    }
                }
            }
        }

        let mut init = worker::RequestInit::new();
        init.with_redirect(worker::RequestRedirect::Manual);
        let req = worker::Request::new_with_init(&url, &init)?;
        let signal = Reflect::get(&worker::js_sys::global(), &"AbortSignal".into())?;
        let timeout = Reflect::get(&signal, &"timeout".into())?.dyn_into::<Function>()?.call1(&signal, &TIMEOUT_MS.into())?;
        let mut res = worker::Fetch::Request(req).send_with_signal(&timeout.unchecked_into::<worker::web_sys::AbortSignal>().into()).await?;
        if res.status_code() != 200 {
            return Err("the keys answered another status than 200".into());
        }
        let text = res.text().await?;
        let body: serde_json::Value = serde_json::from_str(&text).map_err(|e| JsValue::from_str(&e.to_string()))?;

        let headers = worker::Headers::new();
        let _ = headers.set("content-type", "application/json");
        let _ = headers.set("cache-control", &format!("public, max-age={FRESH_SECS}"));
        let _ = headers.set(FETCHED_AT_HEADER, &now.to_string());
        if let Ok(cached_res) = worker::Response::ok(text).map(|r| r.with_headers(headers)) {
            let _ = cache.put(&url, cached_res).await;
        }

        Ok((import_keys(issuer, &body).await?, now))
    }

    /// The key of this `kid`: from the list kept in this isolate, or from the edge cache or team when the list is old
    /// ([`FRESH_SECS`]) or does not have it ([`COOLDOWN_SECS`]). An old list is never used in place of one that cannot be
    /// read. No promise is kept between requests: Workers does not let one wait for another's.
    async fn key(issuer: &str, kid: &str, now: u64) -> Result<JsValue, NoIdentity> {
        let cached = KEYS.with_borrow(|all| all.iter().find(|k| k.issuer == issuer).map(|k| (k.at, k.keys.iter().find(|(id, _)| id == kid).map(|(_, v)| v.clone()))));
        match &cached {
            Some((at, Some(key))) if is_fresh(*at, now) => return Ok(key.clone()),
            Some((at, None)) if in_cooldown(*at, now) => return Err(NoIdentity::Signature),
            _ => {}
        }
        let bypass_cache = should_bypass_edge_cache(cached.as_ref().map(|(at, key)| (*at, key.is_some())), now);
        let (keys, fetched_at) = fetch_keys(issuer, kid, now, bypass_cache).await.map_err(|e| {
            worker::console_error!("the keys of {issuer} cannot be read: {e:?}");
            NoIdentity::Keys
        })?;
        let found = keys.iter().find(|(id, _)| id == kid).map(|(_, v)| v.clone());
        KEYS.with_borrow_mut(|all| {
            all.retain(|k| k.issuer != issuer);
            all.push(Keys { issuer: issuer.into(), at: fetched_at, keys });
        });
        found.ok_or(NoIdentity::Signature)
    }

    pub(crate) async fn verify(app: AccessApp, token: &str, now: u64) -> Result<AccessIdentity, NoIdentity> {
        let (kid, [h, p, s]) = header(token)?;
        let issuer = app.issuer();
        // What it says is read first: a token of another application costs no request for keys. Nothing of it is used
        // before the signature is checked
        let who = claims(p, &issuer, app.aud, now)?;
        let signature = base64url(s).ok_or(NoIdentity::Malformed)?;
        let key = key(&issuer, &kid, now).await?;
        let args = Array::of4(&"RSASSA-PKCS1-v1_5".into(), &key, &Uint8Array::from(&signature[..]), &Uint8Array::from(format!("{h}.{p}").as_bytes()));
        match subtle("verify", &args).await {
            Ok(v) if v.as_bool() == Some(true) => Ok(who),
            _ => Err(NoIdentity::Signature),
        }
    }
}

/// The person of the request, from the value of its `Cf-Access-Jwt-Assertion`, or why there is none.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn identify(app: AccessApp, assertion: Option<&str>, now: u64) -> Result<AccessIdentity, NoIdentity> {
    check::verify(app, assertion.ok_or(NoIdentity::Missing)?, now).await
}

/// There is no Web Crypto outside a Worker: no one is let in.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn identify(_app: AccessApp, _assertion: Option<&str>, _now: u64) -> Result<AccessIdentity, NoIdentity> {
    Err(NoIdentity::Missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const AUD: &str = "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2";
    const STAFF: AccessApp = AccessApp::new("bookstore", AUD);
    const NOW: u64 = 1_800_000_000;

    /// base64url without padding, as a token has it
    fn encode(bytes: &[u8]) -> String {
        const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        bytes
            .chunks(3)
            .flat_map(|c| {
                let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
                (0..=c.len()).map(move |i| ABC[(n >> (18 - 6 * i) & 63) as usize] as char)
            })
            .collect()
    }

    fn person() -> Value {
        json!({ "iss": "https://bookstore.cloudflareaccess.com", "aud": [AUD], "iat": NOW - 10, "nbf": NOW - 10, "exp": NOW + 600, "type": "app", "sub": "7335d417", "email": "clerk@example.com" })
    }

    /// The person's claims with some changed (`null` takes one away)
    fn with(changes: Value) -> Result<AccessIdentity, NoIdentity> {
        let mut claims_ = person();
        for (name, value) in changes.as_object().unwrap() {
            match value {
                Value::Null => claims_.as_object_mut().unwrap().remove(name),
                _ => claims_.as_object_mut().unwrap().insert(name.clone(), value.clone()),
            };
        }
        claims(&encode(claims_.to_string().as_bytes()), &STAFF.issuer(), STAFF.aud, NOW)
    }

    #[test]
    fn a_person_is_known_by_subject_and_email() {
        let who = with(json!({})).unwrap();
        assert_eq!((who.subject(), who.email()), ("7335d417", "clerk@example.com"));
        assert!(with(json!({ "aud": AUD })).is_ok(), "one audience, as text");
        assert!(with(json!({ "aud": ["0".repeat(64), AUD] })).is_ok(), "among others");
        assert!(with(json!({ "nbf": NOW + SKEW, "iat": NOW + SKEW })).is_ok(), "the two clocks may differ a little");
        assert!(with(json!({ "service_token_status": false })).is_ok(), "what Access writes for a person");
    }

    #[test]
    fn everything_else_is_refused() {
        for (changes, why) in [
            (json!({ "iss": "https://elsewhere.cloudflareaccess.com" }), NoIdentity::Issuer),
            (json!({ "iss": null }), NoIdentity::Issuer),
            (json!({ "aud": ["0".repeat(64)] }), NoIdentity::Audience),
            (json!({ "aud": null }), NoIdentity::Audience),
            (json!({ "aud": [] }), NoIdentity::Audience),
            (json!({ "exp": NOW }), NoIdentity::Time),
            (json!({ "exp": null }), NoIdentity::Time),
            (json!({ "exp": "9999999999" }), NoIdentity::Time),
            (json!({ "nbf": NOW + SKEW + 1 }), NoIdentity::Time),
            (json!({ "iat": NOW + SKEW + 1 }), NoIdentity::Time),
            (json!({ "iat": "now" }), NoIdentity::Time),
            (json!({ "type": "org" }), NoIdentity::Kind),
            (json!({ "type": null }), NoIdentity::Kind),
            (json!({ "common_name": "ci.access", "sub": "" }), NoIdentity::Service),
            (json!({ "common_name": "ci.access" }), NoIdentity::Service),
            (json!({ "service_token_id": "1" }), NoIdentity::Service),
            (json!({ "service_token_status": true }), NoIdentity::Service),
            (json!({ "sub": "" }), NoIdentity::NotAPerson),
            (json!({ "sub": " " }), NoIdentity::NotAPerson),
            (json!({ "email": null }), NoIdentity::NotAPerson),
            (json!({ "email": ["clerk@example.com"] }), NoIdentity::NotAPerson),
        ] {
            assert_eq!(with(changes.clone()), Err(why), "{changes}");
        }
        for payload in ["", "e30", "bnVsbA", "W10", "!!", "a"] {
            assert!(claims(payload, &STAFF.issuer(), STAFF.aud, NOW).is_err(), "{payload}");
        }
    }

    #[test]
    fn only_rs256_and_three_parts() {
        let token = |head: Value| format!("{}.p.s", encode(head.to_string().as_bytes()));
        assert_eq!(header(&token(json!({ "alg": "RS256", "kid": "a" }))), Ok(("a".to_string(), [encode(json!({ "alg": "RS256", "kid": "a" }).to_string().as_bytes()).as_str(), "p", "s"])));
        for alg in ["none", "HS256", "RS512", "rs256", "ES256"] {
            assert_eq!(header(&token(json!({ "alg": alg, "kid": "a" }))), Err(NoIdentity::Algorithm), "{alg}");
        }
        assert_eq!(header(&token(json!({ "kid": "a" }))), Err(NoIdentity::Algorithm));
        assert_eq!(header(&token(json!({ "alg": "RS256", "kid": "a", "crit": ["b64"] }))), Err(NoIdentity::Algorithm));
        assert_eq!(header(&token(json!({ "alg": "RS256" }))), Err(NoIdentity::Malformed));
        assert_eq!(header(&token(json!({ "alg": "RS256", "kid": "" }))), Err(NoIdentity::Malformed));
        let good = token(json!({ "alg": "RS256", "kid": "a" }));
        // Two headers of the same name arrive joined with a comma
        for text in ["", "abc", "a.b", &format!("{good}.x"), &format!("{good}, {good}")] {
            assert_eq!(header(text), Err(NoIdentity::Malformed), "{text}");
        }
    }

    #[test]
    fn base64url_reads_its_own_letters_only() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", &[0xff, 0xfe, 0xfd, 0xfc, 0], &(0..=255).collect::<Vec<u8>>()] {
            assert_eq!(base64url(&encode(bytes)).as_deref(), Some(bytes));
        }
        for text in ["a", "YQ==", "a+b/", "YQ\n", "あ"] {
            assert_eq!(base64url(text), None, "{text:?}");
        }
    }

    #[test]
    #[should_panic(expected = "the AUD tag is 64 hexadecimal digits")]
    fn an_application_id_is_not_an_aud_tag() {
        AccessApp::new("bookstore", "2f675fc1-5c3b-4bf1-8709-e879caee75c0");
    }

    #[test]
    fn fetched_at_timestamp_parsing() {
        assert_eq!(parse_fetched_at(Some("1800000000")), Some(1_800_000_000));
        assert_eq!(parse_fetched_at(Some(" 42 ")), Some(42));
        assert_eq!(parse_fetched_at(Some("0")), Some(0));
        for bad in [None, Some(""), Some("   "), Some("-1"), Some("abc"), Some("18446744073709551616")] {
            assert_eq!(parse_fetched_at(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn cache_freshness_and_cooldown_bounds() {
        assert!(is_fresh(NOW, NOW));
        assert!(is_fresh(NOW - (FRESH_SECS - 1), NOW));
        assert!(!is_fresh(NOW - FRESH_SECS, NOW));
        assert!(!is_fresh(NOW - FRESH_SECS - 1, NOW));
        // Clock skew slightly ahead of `now` saturates to 0
        assert!(is_fresh(NOW + 5, NOW));

        assert!(in_cooldown(NOW, NOW));
        assert!(in_cooldown(NOW - (COOLDOWN_SECS - 1), NOW));
        assert!(!in_cooldown(NOW - COOLDOWN_SECS, NOW));
        assert!(!in_cooldown(NOW - COOLDOWN_SECS - 1, NOW));
    }

    #[test]
    fn jwks_kid_lookup_matches_eligible_rs256_keys_only() {
        let body = json!({
            "keys": [
                { "kty": "RSA", "kid": "a", "alg": "RS256", "n": "x", "e": "AQAB" },
                { "kty": "RSA", "kid": "no-alg", "n": "x", "e": "AQAB" },
                { "kty": "RSA", "kid": "rs512", "alg": "RS512", "n": "x", "e": "AQAB" },
                { "kty": "EC", "kid": "ec", "alg": "ES256" }
            ]
        });
        assert!(jwks_has_kid(&body, "a"));
        assert!(jwks_has_kid(&body, "no-alg"));
        assert!(!jwks_has_kid(&body, "rs512"));
        assert!(!jwks_has_kid(&body, "ec"));
        assert!(!jwks_has_kid(&body, "missing"));
        assert!(!jwks_has_kid(&json!({}), "a"));
        assert!(!jwks_has_kid(&json!({ "keys": "x" }), "a"));
    }

    #[test]
    fn unknown_kid_and_edge_cache_bypass_rules() {
        // Cold isolate checks edge cache
        assert!(!should_bypass_edge_cache(None, NOW));
        // Expired isolate entry that previously knew `kid` still checks edge cache
        assert!(!should_bypass_edge_cache(Some((NOW - FRESH_SECS, true)), NOW));
        // Isolate entry missing `kid` within cooldown does not bypass (handled before fetch)
        assert!(!should_bypass_edge_cache(Some((NOW - (COOLDOWN_SECS - 1), false)), NOW));
        // Isolate entry missing `kid` past cooldown bypasses edge cache
        assert!(should_bypass_edge_cache(Some((NOW - COOLDOWN_SECS, false)), NOW));
        assert!(should_bypass_edge_cache(Some((NOW - COOLDOWN_SECS - 10, false)), NOW));

        // Cached JWKS with the requested kid is usable while fresh, rejected once expired
        assert!(can_use_cached_jwks(NOW - 10, NOW, true));
        assert!(can_use_cached_jwks(NOW - (FRESH_SECS - 1), NOW, true));
        assert!(!can_use_cached_jwks(NOW - FRESH_SECS, NOW, true));
        // Cached JWKS omitting kid is usable within cooldown, bypassed at/past cooldown
        assert!(can_use_cached_jwks(NOW - (COOLDOWN_SECS - 1), NOW, false));
        assert!(!can_use_cached_jwks(NOW - COOLDOWN_SECS, NOW, false));
        assert!(!can_use_cached_jwks(NOW - (FRESH_SECS - 1), NOW, false));
    }
}
