//! The Gate and the Shared Renderer (plan chapters 5 and 8). Runs only on Workers.

use std::{future::Future, pin::Pin};

use futures_util::{
    stream::{self, FuturesUnordered},
    StreamExt,
};
use hermet_syntax::base_path::{public_url, site_path};
use std::borrow::Cow;
use worker::{wasm_bindgen::JsCast, *};

use crate::context;
#[cfg(feature = "locales")]
use crate::locale::PageLangs;
use crate::locale::SiteLocale;
#[cfg(feature = "locales")]
use crate::Unlocalized;
use crate::{
    cache_tag_header, cookie_value, decide, login_location, origin_allowed, purge_body,
    same_origin_request, Access, ByteRange, Cache, CachePolicy, Closed, Cookie, DocumentTemplate,
    ExtraHeaders, FileKind, Flow, FormData, Generated, Go, Islands, Markup, Member, Pattern, Purge,
    Resolved, RouteParams, Session, Template, Text, TextKind, Url, BODY_LIMIT, PURGE_PATH,
    TEXT_CSP,
};
use crate::{Locale, NoLocale};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "cloudflare:workers")]
extern "C" {
    /// `import { cache } from "cloudflare:workers"`. workers-rs has no binding for ctx.cache, so it is imported directly (plan 7.4).
    #[wasm_bindgen(thread_local_v2, js_name = cache)]
    static CF_CACHE: JsValue;
}

pub use worker::Result;

/// A fictitious host used when calling the Shared Renderer. The host name is not part of the cache key (plan 7.2).
const SHARED_RENDERER_ORIGIN: &str = "https://shared-renderer.internal";
/// The closing tags the Shared Renderer does not stream and the Gate streams last (plan 8.1).
use crate::prerender::TAIL;

/// A read-only entry point for reading shared data (plan 5.5, chapter 13, D27). Received by Load.
///
/// Only D1 declared with `App::shared_d1` in the manifest can be read, and only a single statement starting with `SELECT` is accepted.
/// Only KV declared with `App::shared_kv` can be read (`kv_text`, `kv_json`, `kv_bytes`, `kv_html`); there is no way to write from here.
/// Not passed to until-deploy cached pages (D18). It cannot reach the Request, cookies, or the user.
#[derive(Clone)]
pub struct Shared {
    #[cfg(target_arch = "wasm32")]
    env: Env,
    /// Natively, `None` while pages are written at build time (`App::write_prerendered`): there is no Worker and nothing to
    /// read from. A page generated at build time (`.prerender()`, `.prerender_each(…)`) has a `load` that does not take `Shared`, so no site code sees such
    /// a value. In the Worker there is always an `Env`, and the field is not an `Option` (it would cost Wasm in every read)
    #[cfg(not(target_arch = "wasm32"))]
    env: Option<Env>,
    names: std::rc::Rc<SharedNames>,
}

/// The shared-data bindings the manifest declared (`App::shared_d1`, `App::shared_kv`). One list for both kinds, behind one
/// `Rc`: every page's load holds a `Shared`, so a second `Rc` there cost about 140 bytes of Wasm per page (2026-11-27).
#[derive(Clone, Default)]
pub(crate) struct SharedNames {
    pub(crate) d1: Vec<&'static str>,
    pub(crate) kv: Vec<&'static str>,
}

impl Shared {
    fn of(env: &Env, names: &std::rc::Rc<SharedNames>) -> Shared {
        #[cfg(target_arch = "wasm32")]
        let env = env.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let env = Some(env.clone());
        Shared {
            env,
            names: names.clone(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn env(&self) -> Result<&Env> {
        Ok(&self.env)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn env(&self) -> Result<&Env> {
        self.env.as_ref().ok_or_else(|| {
            Error::RustError(
                "shared data cannot be read while pages are generated at build time".into(),
            )
        })
    }

    fn statement(&self, db: &str, sql: &str, params: &[JsValue]) -> Result<D1PreparedStatement> {
        if !crate::is_shared(db, &self.names.d1) {
            return Err(Error::RustError(format!(
                "Shared: {db} is not a shared-data D1 declared with App::shared_d1"
            )));
        }
        if !crate::read_only_sql(sql) {
            return Err(Error::RustError(format!(
                "Shared: only reads are accepted (a single statement starting with SELECT): {sql}"
            )));
        }
        self.env()?.d1(db)?.prepare(sql).bind(params)
    }

    /// Reads all matching rows. `params` fill the SQL `?` in order.
    /// `db` (here and below): a typed constant (`hermet::bindings!()`) or a plain name (any string); a KV or R2 constant does not compile.
    pub async fn all<T: serde::de::DeserializeOwned>(
        &self,
        db: impl crate::BindingName<crate::D1>,
        sql: &str,
        params: &[JsValue],
    ) -> Result<Vec<T>> {
        self.statement(db.binding_name(), sql, params)?
            .all()
            .await?
            .results::<T>()
    }

    /// Reads the first row. `None` if there is none.
    pub async fn first<T: serde::de::DeserializeOwned>(
        &self,
        db: impl crate::BindingName<crate::D1>,
        sql: &str,
        params: &[JsValue],
    ) -> Result<Option<T>> {
        self.statement(db.binding_name(), sql, params)?
            .first::<T>(None)
            .await
    }

    /// Reads the first row and takes the `html_column` column out as trusted HTML (`TrustedHtml`) (plan 10.3, D29).
    /// The remaining columns are read as `T`. If the HTML fails the allow-list check, it is an error (the page becomes a 500 and is not stored).
    pub async fn first_html<T: serde::de::DeserializeOwned>(
        &self,
        db: impl crate::BindingName<crate::D1>,
        sql: &str,
        params: &[JsValue],
        html_column: &str,
    ) -> Result<Option<(T, crate::TrustedHtml)>> {
        let Some(mut row) = self
            .statement(db.binding_name(), sql, params)?
            .first::<serde_json::Value>(None)
            .await?
        else {
            return Ok(None);
        };
        let html = row
            .as_object_mut()
            .and_then(|o| o.remove(html_column))
            .and_then(|v| v.as_str().map(str::to_string))
            .ok_or_else(|| {
                Error::RustError(format!(
                    "Shared: column {html_column} is missing or not a string"
                ))
            })?;
        let html = crate::TrustedHtml::checked(html).map_err(|e| {
            Error::RustError(format!(
                "Shared: column {html_column} does not pass the trusted HTML check: {e}"
            ))
        })?;
        let rest = serde_json::from_value::<T>(row).map_err(|e| Error::RustError(e.to_string()))?;
        Ok(Some((rest, html)))
    }

    /// The shared-data KV to read from. Kept private: a `KvStore` could also `.put()` and `.delete()`.
    fn kv_store(&self, kv: &str) -> Result<worker::kv::KvStore> {
        if !crate::is_shared(kv, &self.names.kv) {
            return Err(Error::RustError(format!(
                "Shared: {kv} is not a shared-data KV declared with App::shared_kv"
            )));
        }
        self.env()?.kv(kv)
    }

    /// Reads a text value from a shared-data KV (`App::shared_kv`; plan 5.5, D27; 2026-11-27).
    ///
    /// For all four `kv_*` methods: a key that is not there is `Ok(None)` (a normal case). A KV that was not declared, broken JSON
    /// (`kv_json`) and HTML that fails the check (`kv_html`) are `Err` (the page becomes a 500 and is not stored).
    /// `kv`: a typed constant (`hermet::bindings!()`) or a plain name (any string); a D1 or R2 constant does not compile.
    ///
    /// In production Cloudflare KV is eventually consistent: a render right after a write and a purge may still read the old value
    /// and cache it again. Keep data that must change at once in D1, and data that may lag (notices, settings) in KV.
    pub async fn kv_text(
        &self,
        kv: impl crate::BindingName<crate::Kv>,
        key: &str,
    ) -> Result<Option<String>> {
        let kv = kv.binding_name();
        self.kv_store(kv)?
            .get(key)
            .text()
            .await
            .map_err(|e| shared_kv_err(kv, key, e))
    }

    /// Reads a JSON value from a shared-data KV as `T`. See `kv_text` for a missing key, errors and consistency.
    pub async fn kv_json<T: serde::de::DeserializeOwned>(
        &self,
        kv: impl crate::BindingName<crate::Kv>,
        key: &str,
    ) -> Result<Option<T>> {
        let kv = kv.binding_name();
        let Some(text) = self
            .kv_store(kv)?
            .get(key)
            .text()
            .await
            .map_err(|e| shared_kv_err(kv, key, e))?
        else {
            return Ok(None);
        };
        serde_json::from_str::<T>(&text).map(Some).map_err(|e| {
            Error::RustError(format!(
                "Shared: {kv} key {key} is not the expected JSON: {e}"
            ))
        })
    }

    /// Reads a value from a shared-data KV as bytes. See `kv_text` for a missing key, errors and consistency.
    pub async fn kv_bytes(
        &self,
        kv: impl crate::BindingName<crate::Kv>,
        key: &str,
    ) -> Result<Option<Vec<u8>>> {
        let kv = kv.binding_name();
        self.kv_store(kv)?
            .get(key)
            .bytes()
            .await
            .map_err(|e| shared_kv_err(kv, key, e))
    }

    /// Reads already-converted HTML from a shared-data KV as trusted HTML (`TrustedHtml`; plan 10.3, D29), as `first_html` does for D1.
    /// HTML that fails the allow-list check is an error. See `kv_text` for a missing key, errors and consistency.
    pub async fn kv_html(
        &self,
        kv: impl crate::BindingName<crate::Kv>,
        key: &str,
    ) -> Result<Option<crate::TrustedHtml>> {
        let kv = kv.binding_name();
        let Some(html) = self
            .kv_store(kv)?
            .get(key)
            .text()
            .await
            .map_err(|e| shared_kv_err(kv, key, e))?
        else {
            return Ok(None);
        };
        crate::TrustedHtml::checked(html).map(Some).map_err(|e| {
            Error::RustError(format!(
                "Shared: {kv} key {key} does not pass the trusted HTML check: {e}"
            ))
        })
    }
}

fn shared_kv_err(kv: &str, key: &str, e: impl std::fmt::Display) -> Error {
    Error::RustError(format!("Shared: reading {kv} key {key} failed: {e}"))
}

/// The entry point to the site's bindings (D1, KV, R2, secrets, variables). Used by `Deps`, `GetDeps`, the scheduled job and
/// middleware (plan chapter 13, D27).
///
/// Refused: the session KV (use `Deps::sessions`), Hermet session signing keys (`HERMET_SESSION_KEY_*`; Hermet owns
/// session keys), webhook signing secrets and the tokens of program APIs (Hermet checks both) and the secret of a login flow
/// (`EmailLogin::secret`; Hermet reads it for the codes). Everything
/// else is the site's, including a D1 or KV the Shared Renderer reads (`App::shared_d1`, `App::shared_kv`): a form can write the
/// articles and purge their pages (2026-11-28; before, those were refused here and only the scheduled job could write them).
#[derive(Clone)]
pub struct Bindings {
    pub(crate) env: Env,
    /// The shared-data D1s and KVs (`App::shared_d1`, `App::shared_kv`)
    pub(crate) shared: std::rc::Rc<SharedNames>,
    /// The session KV. Only Hermet reads and writes it (so the site cannot forge sessions)
    sessions_kv: Option<&'static str>,
    /// Names of webhook signing secrets, and of the tokens of program APIs (`Callers::bearer`). Only Hermet reads them,
    /// to check who sends (2026-11-21)
    webhook_secrets: std::rc::Rc<Vec<&'static str>>,
    /// Names of the secrets of login flows (`EmailLogin::secret`). Only Hermet reads them, in the flow's two forms
    login_secrets: std::rc::Rc<Vec<&'static str>>,
    /// The WebSocket routes of the manifest these were made from (`App::websockets`): a handler names a room of one
    /// of these, and of no route that another manifest registered
    pub(crate) websockets: u64,
}

impl Bindings {
    /// The read-only entry point the Shared Renderer's loads use, for the same declared D1s and KVs (the one place a `Shared` is made from them)
    pub(crate) fn shared(&self) -> Shared {
        Shared::of(&self.env, &self.shared)
    }

    fn check(&self, name: &str) -> Result<()> {
        match crate::binding_refusal(
            name,
            self.sessions_kv,
            &self.webhook_secrets,
            &self.login_secrets,
        ) {
            Some(why) => Err(Error::RustError(why)),
            None => Ok(()),
        }
    }

    /// `name`: a typed constant (`hermet::bindings!()`) or a plain name (any string). A constant of another kind does not compile.
    pub fn d1(&self, name: impl crate::BindingName<crate::D1>) -> Result<D1Database> {
        let name = name.binding_name();
        self.check(name)?;
        self.env.d1(name)
    }

    /// `name`: a typed constant (`hermet::bindings!()`) or a plain name (any string). A constant of another kind does not compile.
    pub fn kv(&self, name: impl crate::BindingName<crate::Kv>) -> Result<worker::kv::KvStore> {
        let name = name.binding_name();
        self.check(name)?;
        self.env.kv(name)
    }

    /// The bucket, for what the site does with R2 by itself (`put`, `get`, `list`, `delete`): an email it received, a file
    /// it made. A file a visitor sends in a form goes to R2 through `Form::upload`, and a file the site hands out is a
    /// `File::r2`: both take the binding's name, and need no bucket from here.
    ///
    /// R2 has to know the length of a stream it stores: `worker::FixedLengthStream::wrap(stream, length)` says it.
    ///
    /// `name`: a typed constant (`hermet::bindings!()`) or a plain name (any string). A constant of another kind does not compile.
    pub fn r2(&self, name: impl crate::BindingName<crate::R2>) -> Result<worker::Bucket> {
        let name = name.binding_name();
        self.check(name)?;
        self.env.bucket(name)
    }

    /// The objects of a Durable Object class the Worker exports, by the binding's name: workers-rs's namespace, from
    /// which a handler picks one object (`get_by_name("home")`) and calls it (`fetch_with_str`, `fetch_with_request`).
    /// The class and the binding are declared in `cloudflare.rs` (`Worker::exports`, `bindings::durable_object()`).
    ///
    /// A call reaches the class's `fetch`, which can read and can change the object's state. That a GET (a page, a
    /// Server Island, `Api::get`) changes nothing is the site's to keep, as it is with D1. The `load` of a page whose
    /// HTML is shared gets `Shared`, which has no Durable Object.
    ///
    /// `name`: a typed constant (`hermet::bindings!()`) or a plain name (any string). A constant of another kind does not compile.
    pub fn durable_object(
        &self,
        name: impl crate::BindingName<crate::DurableObject>,
    ) -> Result<worker::ObjectNamespace> {
        let name = name.binding_name();
        self.check(name)?;
        // Hermet's bindings to the two classes of the WebSocket routes: a room is called by Hermet alone
        if name.starts_with(crate::websocket::WEBSOCKET_BINDING_PREFIX) {
            return Err(Error::RustError("a binding of the WebSocket routes is Hermet's and cannot be used here (a handler sends to a room with Deps::room)".into()));
        }
        self.env.durable_object(name)
    }

    pub fn secret(&self, name: &str) -> Result<String> {
        self.check(name)?;
        Ok(self.env.secret(name)?.to_string())
    }

    /// Reached through `Deps::email`, `context::Webhook::email`, `context::Queue::email`, `context::IncomingEmail::email` and `context::Cron::email` only: `GetDeps` holds the same `Bindings`, and a page or a
    /// Server Island must not send.
    pub(crate) fn email(&self, name: &str) -> Result<SendEmail> {
        self.check(name)?;
        self.env.send_email(name)
    }

    /// Reached through `Deps::queue`, `context::Webhook::queue`, `context::Cron::queue`, `context::IncomingEmail::queue` and `context::Queue::queue` only, for the reason
    /// `email` is: a page or a Server Island must not send.
    pub(crate) fn queue<T>(&self, name: crate::Queue<T>) -> Result<crate::QueueSender<T>> {
        self.check(name.name())?;
        Ok(crate::QueueSender::new(self.env.queue(name.name())?))
    }

    /// Reached through `Deps::ai`, `context::Webhook::ai`, `context::ProgramApi::ai`, `context::Cron::ai`,
    /// `context::IncomingEmail::ai` and `context::Queue::ai` only: a page or a Server Island must not start a call that is billed.
    pub(crate) fn ai(&self, name: &str) -> Result<worker::Ai> {
        self.check(name)?;
        self.env.ai(name)
    }

    pub fn var(&self, name: &str) -> Result<String> {
        self.check(name)?;
        Ok(self.env.var(name)?.to_string())
    }
}

/// Where sessions are stored and their rules (plan 7.3, D9, D28). Passed to `App::sessions` in the manifest.
///
/// The cookie holds only an unguessable ID (a 128-bit random value); the contents (who, which member type, small settings) live in KV.
/// Hermet owns how IDs are made, the cookie format (`__Host-`, HttpOnly, Secure, SameSite=Lax), expiry, regeneration on every login,
/// and deletion on logout. The site (its login handler) decides who the person is and which member type they have.
#[derive(Clone)]
pub struct Sessions {
    pub(crate) kv: &'static str,
    ttl_days: u32,
    members: Vec<Member>,
}

impl Sessions {
    /// The name of the KV binding. Only Hermet uses this KV; `Deps::bindings` and middleware cannot reach it.
    /// A typed constant (`hermet::bindings!()`) or a plain name; a constant of another kind does not compile.
    pub fn kv(binding: impl Into<crate::Kv>) -> Self {
        Sessions {
            kv: binding.into().name(),
            ttl_days: 30,
            members: Vec::new(),
        }
    }

    /// How many days after login a session expires (default 30). From 1 day up to `SESSION_TTL_MAX_DAYS` (400 days).
    /// Revocation and logout markers are kept for the limit, so sessions longer than the limit cannot be created (plan 7.3).
    pub fn ttl_days(mut self, days: u32) -> Self {
        assert!(
            (1..=crate::SESSION_TTL_MAX_DAYS).contains(&days),
            "Sessions::ttl_days must be between 1 and {} days (got {days})",
            crate::SESSION_TTL_MAX_DAYS
        );
        self.ttl_days = days;
        self
    }

    /// Member types allowed in a session. Stored names are checked against those declared here. An unknown name is treated as a guest.
    pub fn members(mut self, members: impl IntoIterator<Item = Member>) -> Self {
        self.members = members.into_iter().collect();
        self
    }

    pub(crate) fn ttl_secs(&self) -> u64 {
        self.ttl_days as u64 * 24 * 3600
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredSession {
    user: String,
    member: String,
    #[serde(default)]
    values: Vec<(String, String)>,
    /// Expiry time (Unix seconds). The cookie Max-Age and the KV expiry are aligned to this time. Required (a session without it cannot be read and becomes a guest)
    expires: u64,
    /// Creation time (Unix milliseconds). Invalid if earlier than a `revoke_user` marker. Required
    created: u64,
    /// The session protection version (`SESSION_FORMAT_VERSION`). Earlier versions (0 for the form without a version) are not accepted
    #[serde(default)]
    v: u32,
}

pub(crate) fn now_ms() -> u64 {
    worker::Date::now().as_millis()
}

fn now_secs() -> u64 {
    worker::Date::now().as_millis() / 1000
}

/// KV expiry cannot be shorter than 60 seconds.
fn kv_ttl(expires: u64) -> u64 {
    expires.saturating_sub(now_secs()).max(60)
}

/// 16 random bytes (Web Crypto getRandomValues).
pub(crate) fn random_16() -> Result<[u8; 16]> {
    use worker::js_sys::{global, Function, Reflect, Uint8Array};
    let crypto = Reflect::get(&global(), &"crypto".into())?;
    let get = Reflect::get(&crypto, &"getRandomValues".into())?
        .dyn_into::<Function>()
        .map_err(|_| Error::RustError("crypto.getRandomValues is not available".into()))?;
    let buf = Uint8Array::new_with_length(16);
    get.call1(&crypto, &buf)?;
    let mut out = [0u8; 16];
    buf.copy_to(&mut out);
    Ok(out)
}

/// The value of the session key of this number (the secret `HERMET_SESSION_KEY_<number>`), when the Worker has one
/// in the form `hermet deploy` makes. A value in another form is not a key: a short one typed in by hand would make
/// MACs that can be guessed.
pub(crate) fn cookie_key(env: &Env, number: u32) -> Option<String> {
    use worker::js_sys::Reflect;
    let value = Reflect::get(env, &JsValue::from(hermet_syntax::session_key_name(number)))
        .ok()?
        .as_string()?;
    hermet_syntax::session_key_value_ok(&value).then_some(value)
}

/// The session key new cookies are made with: the one with the highest number among the Worker's secrets. A key
/// added later (`hermet session-key add`) has a higher number, so it is used as soon as the Worker runs with that
/// secret (no deploy is needed), and the cookies of the keys before it are still read until those keys are removed.
/// `Err` says what is missing.
pub(crate) fn newest_cookie_key(env: &Env) -> std::result::Result<(u32, String), String> {
    use worker::js_sys::Reflect;
    let names =
        Reflect::own_keys(env).map_err(|_| "the Worker's bindings cannot be listed".to_string())?;
    let Some(number) = names
        .iter()
        .filter_map(|name| name.as_string())
        .filter_map(|name| hermet_syntax::session_key_number(&name))
        .max()
    else {
        return Err(format!(
            "the Worker has no session key (a secret named {}): `hermet deploy` makes one, and `hermet dev` keeps one of its own",
            hermet_syntax::session_key_name(1)
        ));
    };
    match cookie_key(env, number) {
        Some(key) => Ok((number, key)),
        None => Err(format!(
            "the secret {} is not a session key in the form Hermet makes (43 characters of base64url); add a new one with `hermet session-key add`",
            hermet_syntax::session_key_name(number)
        )),
    }
}

#[cfg_attr(test, derive(Debug))]
struct SessionKvValues {
    text: Option<String>,
    ended: Option<String>,
    revoked: Option<String>,
}

/// Extracts the session, logout marker, and revocation marker from a `kv.get_bulk` response map.
/// Fails closed if any requested key is absent from the map, and preserves `Some("")` distinct from `None`.
fn extract_session_kv_values(
    mut values: std::collections::HashMap<String, Option<String>>,
    session_key: &str,
    ended_key: &str,
    revoked_key: &str,
) -> std::result::Result<SessionKvValues, &'static str> {
    let text = values
        .remove(session_key)
        .ok_or("KV bulk read omitted session entry")?;
    let ended = values
        .remove(ended_key)
        .ok_or("KV bulk read omitted ended entry")?;
    let revoked = values
        .remove(revoked_key)
        .ok_or("KV bulk read omitted revoked entry")?;
    Ok(SessionKvValues {
        text,
        ended,
        revoked,
    })
}

/// Reads the session from the request cookie. The session is `None` if there is no cookie, the form is wrong, the cookie's MAC is not one this site's
/// session keys make, the expiry the cookie carries has come, it is not in KV, or the member type is unknown. Nothing is read for a cookie whose MAC
/// is not the site's, or whose expiry has come: such a value reaches neither KV nor the record of a user's WebSocket connections, and the request
/// goes on as a guest's (for an expired cookie, a logout then answers at once and deletes the cookie; Issue #322).
/// The ID is returned whenever the cookie has the right form and the site's MAC, and has not expired, with whether KV showed a session
/// for it (`stored`) and whether it has its logout marker (`logged_out`; the session is then `None`, and KV is not looked at for it any
/// further). `SessionCtl::start` retires only a stored one; `end` retires a stored one, asks the record about a logged-out one, and deletes
/// the others.
pub(crate) async fn load_session(
    sessions: Option<&Sessions>,
    env: &Env,
    cookie_header: Option<&str>,
) -> Result<(Option<std::rc::Rc<CookieId>>, Option<Session>)> {
    let Some(cfg) = sessions else {
        return Ok((None, None));
    };
    let Some(parsed) = cookie_header
        .and_then(|h| cookie_value(h, &crate::session::session_cookie()))
        .and_then(crate::parse_session_cookie)
    else {
        return Ok((None, None));
    };
    // The MAC is checked before anything is read: only a value this site issued goes further. A key number the
    // Worker has no key for (a removed key, or a number somebody made up) is refused the same way
    if !cookie_key(env, parsed.key).is_some_and(|key| parsed.made_with(&key)) {
        return Ok((None, None));
    }
    // The expiry the cookie carries is the session's own, signed with the rest (a cookie of the form of before has
    // none, and the session store decides). Past it the session cannot be used and its ID can have no new
    // connection, so nothing is read or told for it (Issue #322; before, such a cookie cost three KV reads, and at a
    // logout a deletion and a call to the record, every time it was sent)
    if parsed.expired(now_secs()) {
        return Ok((None, None));
    }
    let (tag, id) = (parsed.tag, parsed.id);
    // Read the session, the logout marker, and the user's revocation marker in a single bulk KV request (the cookie holds the user tag,
    // so the third key is known before the session contents are read. Plan 7.3)
    let kv = env.kv(cfg.kv)?;
    let keys = [
        crate::session_key(id),
        crate::ended_key(id),
        crate::revoked_key(tag),
    ];
    let values = kv
        .get_bulk(&keys)
        .text()
        .await
        .map_err(|e| Error::RustError(e.to_string()))?;
    let SessionKvValues {
        text,
        ended,
        revoked,
    } = extract_session_kv_values(values, &keys[0], &keys[1], &keys[2])
        .map_err(|e| Error::RustError(e.to_string()))?;
    // The cookie's ID, made once (nothing below waits): what is learned of its session is written into it, and it
    // is handed on behind one pointer, from one place
    let mut cookie = CookieId {
        key_number: parsed.key,
        id: id.to_string(),
        stored: false,
        logged_out: false,
        tag: tag.to_string(),
        times: None,
        signed_expires_ms: parsed.expires.map(|secs| secs.saturating_mul(1000)),
    };
    // A logged-out ID is not accepted even if the session was written back (plan 7.3). Its ID is kept all the same:
    // a logout sent again asks the record of the user's WebSocket connections for the state of the closing, which
    // the earlier logout may not have told (Issue #308). The tag is the cookie's, which the MAC covers
    if ended.is_some() {
        cookie.logged_out = true;
        return Ok((Some(std::rc::Rc::new(cookie)), None));
    }
    let session = 'session: {
        let Some(text) = text else {
            break 'session None;
        };
        cookie.stored = true;
        let Ok(stored) = serde_json::from_str::<StoredSession>(&text) else {
            break 'session None;
        };
        // Even a session refused below may have to be retired on logout or login. Route its closing to
        // the owner KV identified, while still rejecting a mismatch with the original cookie.
        let owner_matches = cookie.bind_owner(&stored.user);
        // The session's own times: when it was created, and the last moment at which it can be used (the expiry below)
        cookie.times = Some((
            stored.created,
            stored
                .expires
                .min(stored.created / 1000 + cfg.ttl_secs())
                .saturating_mul(1000),
        ));
        // Sessions created under an earlier protection version are not accepted (markers of the earlier version left in KV do not get the new protection. Plan 7.3)
        if !crate::session_version_ok(stored.v) {
            break 'session None;
        }
        // Expiry: the earlier of the stored expiry and "creation time + current TTL" (if the TTL is shortened, earlier sessions expire after that length too,
        // so old sessions do not pass after a revocation marker is gone. Plan 7.3). KV expiry has 60-second granularity, so the time is checked too
        if crate::session_expired(stored.expires, stored.created, cfg.ttl_secs(), now_secs()) {
            break 'session None;
        }
        // Whether the user tag in the cookie matches the person in the session (prevents switching to someone else's tag to dodge a revocation marker)
        if !owner_matches {
            break 'session None;
        }
        // The marker that revoked the user's sessions (revoke_user). Sessions created before the marker are invalid (plan 7.3, D37).
        // Also invalid if the marker value cannot be read as a time (a broken marker must not let a revoked user through)
        if let Some(revoked) = revoked {
            match crate::revoked_by(&revoked, stored.created) {
                Ok(false) => {}
                Ok(true) => break 'session None,
                Err(()) => {
                    console_warn!("session: the revocation marker revoked:{tag} is not a valid time, so the session is rejected (fix or delete the marker)");
                    break 'session None;
                }
            }
        }
        let Some(member) = cfg
            .members
            .iter()
            .copied()
            .find(|m| m.name() == stored.member)
        else {
            console_warn!(
                "session: treating a session with undeclared member type {} as a guest",
                stored.member
            );
            break 'session None;
        };
        Some(Session {
            user: crate::User { id: stored.user },
            member,
            values: stored.values,
        })
    };
    Ok((Some(std::rc::Rc::new(cookie)), session))
}

/// The session ID of the request's cookie, and whether KV showed a session stored under it. No session there is the
/// ordinary state of a cookie whose session has expired (KV drops it at its TTL), and the rare one of a session created
/// elsewhere a moment ago.
pub(crate) struct CookieId {
    pub(crate) key_number: u32,
    pub(crate) id: String,
    stored: bool,
    /// The ID has its logout marker: an earlier logout (or a login that replaced the session) retired it. The
    /// session is not accepted, `stored` is false, and `times` is `None`
    logged_out: bool,
    /// The stored owner's tag when known, otherwise the tag supplied by the cookie
    pub(crate) tag: String,
    /// Of a session KV showed and that could be read: when it was created (Unix milliseconds), and the last moment
    /// at which it can be used (Unix milliseconds)
    pub(crate) times: Option<(u64, u64)>,
    /// The session's expiry the cookie carried under the site's MAC (Unix milliseconds). `None` for a cookie of the
    /// form of before
    signed_expires_ms: Option<u64>,
}

impl CookieId {
    /// Returns whether the cookie named the same owner. The revocation read used the original tag,
    /// so a mismatch must never authenticate the request.
    fn bind_owner(&mut self, user: &str) -> bool {
        let supplied = std::mem::replace(&mut self.tag, crate::user_tag(user));
        supplied == self.tag
    }
}

/// Starts and ends sessions and changes settings. Used from `Deps::sessions`.
#[derive(Clone)]
pub struct SessionCtl {
    // Fixed before site code can look up membership. Shared by all clones in a handler.
    decision_ms: u64,
    // This number can postpone logout, never identify a session or authorize a write.
    unchecked_key: Option<u32>,
    cfg: Option<std::rc::Rc<Sessions>>,
    env: Env,
    /// The request's cookie: its session ID, whether KV showed a session stored under it, its user tag and the
    /// session's times (see `CookieId`). One value shared by the clones
    cookie: Option<std::rc::Rc<CookieId>>,
    /// What a manifest with a WebSocket route carries: the end of a session is told to the record of the user's
    /// connections through it. `None` where the manifest registers no route and the Worker has neither of Hermet's
    /// two classes: there are no such connections
    websockets: Option<&'static crate::websocket::WebSocketHooks>,
    current: Option<Session>,
    /// A marker placed by `revoke_user` within this request (user ID, time). Keeps a `start` right after it from being invalidated by that marker
    revoked: std::rc::Rc<std::cell::RefCell<Vec<(String, u64)>>>,
    /// The ID of the session `start` made in this request, if it did. `id` and `current` are the request's cookie and stay
    /// as they came; from `start` on, the session of this visitor is this one: `end` ends it, a second `start` replaces
    /// it, and `set` says that its values belong in `start` (see `set`). Shared by clones, like `revoked`: a helper given
    /// `deps.clone()` may be the one that calls `start`.
    started: std::rc::Rc<std::cell::RefCell<Option<String>>>,
    /// Whether the cookie's ID was retired in this request (by `start` or `end`). It is retired once: the marker is one
    /// KV key, KV takes one write a second to a key, and a second `start`, or `end` after `start`, would write it again
    /// and be refused (429) with the first half of its work done.
    cookie_retired: std::rc::Rc<std::cell::Cell<bool>>,
    /// For Hermet's own tests: which write of a logout fails in this request (see `test_marker_fault`). 0: none
    #[cfg(feature = "test-faults")]
    marker_fault: std::rc::Rc<std::cell::Cell<u8>>,
}

fn code_requested_ms(expires: u64, minutes: u32) -> u64 {
    expires
        .saturating_sub(u64::from(minutes) * 60)
        .saturating_mul(1000)
}

fn session_start_ms(decision_ms: u64, own_revocation: Option<u64>) -> u64 {
    own_revocation.map_or(decision_ms, |at| decision_ms.max(at.saturating_add(1)))
}

// The same deadline governs the KV value, the signed expiry and the browser cookie.
// A revocation issued here can advance created by a millisecond across a second boundary.
fn session_deadline(created_ms: u64, ttl_secs: u64, now: u64) -> u64 {
    (created_ms / 1000).min(now).saturating_add(ttl_secs)
}

fn awaiting_key(number: u32, newest: Option<u32>) -> bool {
    newest.is_none_or(|available| number > available)
}

impl SessionCtl {
    fn cfg(&self) -> std::result::Result<&Sessions, Reject> {
        self.cfg.as_deref().ok_or_else(|| {
            Reject::Internal(Error::RustError("App::sessions is not declared".into()))
        })
    }

    /// `Err` (500) when the manifest has no `App::sessions`. For Hermet's own handlers that end in `start`: asked
    /// before their first step, so that nothing is sent or used when the session could not be started.
    fn declared(&self) -> std::result::Result<(), Reject> {
        self.cfg().map(|_| ())
    }

    fn kv(&self) -> std::result::Result<worker::kv::KvStore, Reject> {
        Ok(self.env.kv(self.cfg()?.kv)?)
    }

    async fn save(&self, id: &str, stored: &StoredSession) -> std::result::Result<(), Reject> {
        if !crate::session_values_ok(&stored.values) {
            return Err(Reject::BadRequest);
        }
        let text = serde_json::to_string(stored)
            .map_err(|e| Reject::Internal(Error::RustError(e.to_string())))?;
        #[cfg(feature = "test-faults")]
        if self.marker_fault.get() == 4 {
            return Err(Reject::Internal(Error::RustError(
                "test fault: the session is not written".into(),
            )));
        }
        self.kv()?
            .put(&crate::session_key(id), text)
            .map_err(kv_err)?
            .expiration_ttl(kv_ttl(stored.expires))
            .execute()
            .await
            .map_err(kv_err)
    }

    /// Call on login. Creates and stores a new ID and returns Set-Cookie (ends the current session, if any.
    /// The ID is regenerated on every login, so nobody can be made to log in with an ID someone else planted).
    ///
    /// **A login that fails leaves the visitor as they were.** The steps are in this order (2026-12-13; before, the
    /// earlier session was ended first, and a login refused for its values, or one whose write failed, left the
    /// visitor logged out):
    ///
    /// 1. The values are checked. Values that are refused (a key with a character outside the allowed ones, or more
    ///    than 2 KB in total: `Reject::BadRequest`) end here: nothing was written, and the earlier session stands.
    /// 2. The new session is stored. A write that fails ends here, with the earlier session as it was.
    /// 3. The earlier session is ended (its logout marker, the deletion of its stored session and, on a site with a
    ///    WebSocket route, the closing of its connections). If its marker cannot be written, the login fails: the
    ///    new session is deleted again, and its ID was given to nobody, so the visitor has the earlier session and
    ///    no other. (On a site with Hermet's two WebSocket classes, the earlier session has two markers, as at a
    ///    logout: when the one for the rooms was written and the logout marker failed, the earlier session is still
    ///    accepted and its rooms close its connections, until a login or a logout that succeeds ends it.)
    ///
    /// The cookie's old ID is retired only if KV showed a session under it. A cookie whose session has expired is what a
    /// returning visitor usually has: retiring it would cost every such login two more KV operations for nothing, and a
    /// failure of those would fail the login. (`end` deletes an unseen one; see there.)
    ///
    /// What this leaves: a session created elsewhere a moment ago, not yet visible to KV here, is not retired by a login
    /// here with its cookie. It stays valid until it expires, as a session on another device does; whoever holds that
    /// cookie value could use it until then. `revoke_user` ends a user's sessions without needing to see them.
    ///
    /// On a site with a WebSocket route, the connections of the earlier session are closed as well, as at a logout.
    /// This call answers nothing about that closing; [`SessionCtl::start_with_disconnect`] does.
    pub async fn start(
        &self,
        user: crate::User,
        member: Member,
        values: &[(&str, &str)],
    ) -> std::result::Result<Cookie, Reject> {
        let ttl_secs = self.cfg()?.ttl_secs();
        Ok(self.start_for(user, member, values, ttl_secs).await?.0)
    }

    /// `start`, with the state of the closing of the earlier session's WebSocket connections in the answer.
    ///
    /// `Ok` says that the new session is stored and the earlier one has ended: answer with `cookie`, whatever
    /// `closing` is. `closing` and `retry` are about the session this login replaced (the one of the request's
    /// cookie), with the meaning they have in [`SessionCtl::end_with_disconnect`]: with `Pending` or `Unrecorded`,
    /// `retry` is the value for [`SessionCtl::retry_session_disconnect`]. When the login replaced no session (a
    /// guest, or a cookie whose ID KV did not show), the answer is `Complete`.
    ///
    /// On a site without a WebSocket route the answer is always `Complete`, unless the mode still keeps Hermet's two
    /// classes (`Worker::websockets`): a room can hold the connections of a route taken out of the manifest, so
    /// the record is told there as well, and the answer can be `Pending` or `Unrecorded` as on a site with a route.
    pub async fn start_with_disconnect(
        &self,
        user: crate::User,
        member: Member,
        values: &[(&str, &str)],
    ) -> std::result::Result<Started, Reject> {
        let ttl_secs = self.cfg()?.ttl_secs();
        let (cookie, told) = self.start_for(user, member, values, ttl_secs).await?;
        let (closing, retry) = match (told, self.cookie.as_deref()) {
            (Some(told), _) => told,
            // An earlier `start` or `end` retired the ID in this request: the record is asked for the state as it is now
            (None, Some(earlier)) if earlier.stored => self.closing_of(earlier).await?,
            (None, _) => (crate::Closing::Complete, None),
        };
        Ok(Started {
            cookie,
            closing,
            retry,
        })
    }

    /// For Hermet's own tests: makes the record of a user's WebSocket connections fail its next calls that tell of
    /// a closing. `fail:<n>`: the next n are not carried out; `lose-answer:<n>`: the next n are carried out and
    /// their answer is lost.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_record_fault(
        &self,
        user: &crate::User,
        fault: &str,
    ) -> std::result::Result<(), Reject> {
        crate::members::test_fault(&self.env, &user.id, fault)
            .await
            .map_err(Reject::Internal)
    }

    /// For Hermet's own tests: what the record of a user's connections did since it was last asked (JSON: `calls`,
    /// `loads`, `saves`, `record_writes`, `alarm_writes`, `alarm_runs`, `notices`, `stored_bytes`).
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_record_counts(
        &self,
        user: &crate::User,
    ) -> std::result::Result<String, Reject> {
        crate::members::test_counts(&self.env, &user.id)
            .await
            .map_err(Reject::Internal)
    }

    /// For Hermet's own tests: `revoke_user` as the Gate of 0.11.0 carries it out, for the time two versions run
    /// side by side. It tells the record without asking it to write the session store, and writes the marker
    /// itself with the time the record answered, `wait_ms` after the answer (a write that reaches KV late).
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_revoke_user_as_gate_of_before(
        &self,
        user: &crate::User,
        wait_ms: u64,
    ) -> std::result::Result<(), Reject> {
        match crate::members::test_user_revoked_as_before(&self.env, &user.id, now_ms()).await {
            crate::members::Told::Done(revoked) => {
                worker::Delay::from(std::time::Duration::from_millis(wait_ms)).await;
                self.mark_revoked(user, revoked.latest_ms, None).await
            }
            _ => Err(Reject::Internal(Error::RustError(
                "test: the record did not take the revocation".into(),
            ))),
        }
    }

    /// For Hermet's own tests: makes one write of a logout or a login fail, for the rest of this request, as a KV
    /// write that fails does. `ended-ref`: the marker a room reads (`ended_ref_key`); `ended`: the logout marker;
    /// `delete`: the deletion of the stored session; `save`: the write of a session (`start`, `set`).
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub fn test_marker_fault(&self, fault: &str) {
        self.marker_fault.set(match fault {
            "ended-ref" => 1,
            "ended" => 2,
            "delete" => 3,
            "save" => 4,
            _ => 0,
        });
    }

    /// For Hermet's own tests: takes the stored session of the request's cookie out of KV and changes nothing
    /// else, so that the next request comes with an ID KV does not show, as that of a session created elsewhere a
    /// moment ago does. The session is put aside under another key, for `test_remember_session`.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_forget_session(&self) -> std::result::Result<(), Reject> {
        let Some(cookie) = self.cookie.as_deref() else {
            return Ok(());
        };
        let kv = self.kv()?;
        if let Some(text) = kv
            .get(&crate::session_key(&cookie.id))
            .text()
            .await
            .map_err(kv_err)?
        {
            kv.put(&format!("hermet-test:forgotten:{}", cookie.id), text)
                .map_err(kv_err)?
                .expiration_ttl(3600)
                .execute()
                .await
                .map_err(kv_err)?;
        }
        kv.delete(&crate::session_key(&cookie.id))
            .await
            .map_err(kv_err)
    }

    /// For Hermet's own tests: puts back the stored session `test_forget_session` took out, whatever happened to
    /// its key since: what a location shows that has not seen a logout's deletion yet.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_remember_session(&self) -> std::result::Result<(), Reject> {
        let Some(cookie) = self.cookie.as_deref() else {
            return Ok(());
        };
        let kv = self.kv()?;
        let Some(text) = kv
            .get(&format!("hermet-test:forgotten:{}", cookie.id))
            .text()
            .await
            .map_err(kv_err)?
        else {
            return Err(Reject::Internal(Error::RustError(
                "test: no session was put aside for this cookie".into(),
            )));
        };
        kv.put(&crate::session_key(&cookie.id), text)
            .map_err(kv_err)?
            .expiration_ttl(3600)
            .execute()
            .await
            .map_err(kv_err)
    }

    /// For Hermet's own tests: a session that expires in `seconds`.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn start_expiring_in(
        &self,
        user: crate::User,
        member: Member,
        values: &[(&str, &str)],
        seconds: u64,
    ) -> std::result::Result<Cookie, Reject> {
        Ok(self.start_for(user, member, values, seconds).await?.0)
    }

    /// The new session's cookie, and what the record of the user's connections answered about the closing of the
    /// session this call retired (`None`: it retired none).
    async fn start_for(
        &self,
        user: crate::User,
        member: Member,
        values: &[(&str, &str)],
        ttl_secs: u64,
    ) -> std::result::Result<(Cookie, Option<Told>), Reject> {
        let cfg = self.cfg()?;
        if !cfg.members.contains(&member) {
            return Err(Reject::Internal(Error::RustError(format!(
                "{} is not declared in Sessions::members",
                member.name()
            ))));
        }
        // The key the cookie will be made with, found before anything is written: a Worker without one stores no
        // session that nobody could use
        let (key_number, key) = newest_cookie_key(&self.env)
            .map_err(|why| Reject::Internal(Error::RustError(format!("session: {why}"))))?;
        let id = crate::session_id_from(&random_16()?);
        // The Workers clock only advances after waiting (I/O), so a start right after revoke_user in the same handler
        // can get the same millisecond. The marker means "anything created at or before this time is invalid", so create it 1 ms after the marker
        let revoked_at = self
            .revoked
            .borrow()
            .iter()
            .filter(|(u, _)| *u == user.id)
            .map(|(_, at)| *at)
            .max();
        let created = session_start_ms(self.decision_ms, revoked_at);
        let expires = session_deadline(created, ttl_secs, now_secs());
        let stored = StoredSession {
            user: user.id.clone(),
            member: member.name().to_string(),
            values: values
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            expires,
            created,
            v: crate::SESSION_FORMAT_VERSION,
        };
        // The values are checked before anything is written or ended: a login refused for them changes nothing
        // (`save` checks them again, as it does for `set`)
        if !crate::session_values_ok(&stored.values) {
            return Err(Reject::BadRequest);
        }
        // The new session is stored first, and the earlier ones are ended after it: a write that fails here leaves
        // the visitor with the session they came with
        self.save(&id, &stored).await?;
        let told = match self.retire_earlier().await {
            Ok(told) => told,
            Err(e) => {
                // The login fails, so the new session must not stay. Its ID was given to nobody (no cookie is
                // answered), so a deletion that fails leaves a stored session nobody can use, until it expires.
                // The ID is not logged: it is a credential
                if let Err(gone) = self.delete_stored(&id).await {
                    console_warn!("session: a login failed after its new session was stored, and that session could not be deleted ({}); its ID was given to nobody, and it stays until it expires", why_not_deleted(&gone));
                }
                return Err(e);
            }
        };
        *self.started.borrow_mut() = Some(id.clone());
        let value = crate::session_cookie_value(
            &crate::user_tag(&stored.user),
            &id,
            key_number,
            &key,
            stored.expires,
        );
        // Account for time spent saving the session and retiring its predecessor.
        let remaining = stored.expires.saturating_sub(now_secs());
        Ok((
            Cookie::new(&crate::session::session_cookie(), &value)
                .ok_or(Reject::BadRequest)?
                .max_age(remaining as u32),
            told,
        ))
    }

    /// Ends the sessions a `start` replaces: the one of the request's cookie, and the one an earlier `start` made
    /// in this request. Answers what the record said about the closing of the cookie's session, when this call
    /// retired it.
    async fn retire_earlier(&self) -> std::result::Result<Option<Told>, Reject> {
        let told = self.retire_cookie_id().await?;
        // A second start in the same request replaces the first: that session is retired like the cookie's. It is
        // forgotten only once that worked, so a failure leaves it reachable (by `end`, or by trying again)
        let earlier = self.started.borrow().clone();
        if let Some(earlier) = earlier {
            self.retire(&earlier, false).await?;
            self.started.borrow_mut().take();
        }
        Ok(told)
    }

    /// Retires the cookie's ID if KV showed a session under it, once in a request (`cookie_retired`), and hands the
    /// session's WebSocket connections to the closing.
    ///
    /// The markers are written first: if one of them fails, nothing is deleted and the record is not told. After them,
    /// the stored session is deleted and the record is told at the same time.
    ///
    /// `Some`: the ID was retired by this call, and this is what the record answered about the closing. The record
    /// is told once for it: a second call right after would carry the same notices to the rooms a second time.
    async fn retire_cookie_id(&self) -> std::result::Result<Option<Told>, Reject> {
        if let Some(cookie) = self
            .cookie
            .as_deref()
            .filter(|cookie| cookie.stored && !self.cookie_retired.get())
        {
            self.write_retire_markers(&cookie.id, true).await?;
            self.cookie_retired.set(true);
            return Ok(Some(
                delete_and_tell(
                    self.delete_stored_best_effort(&cookie.id),
                    self.closing_of(cookie),
                )
                .await?,
            ));
        }
        Ok(None)
    }

    /// Tells the record of the user's WebSocket connections that the cookie's session has ended, and answers the
    /// state of the closing with, while it is pending, the value that goes on with it. The record closes the
    /// session's connections and gives no new permission for it; where a room does not confirm, the record tries
    /// again by itself. A deployment with neither class has no record to contact:
    /// `Complete`, and nothing is called.
    ///
    /// An ID KV did not show (`!cookie.stored`) is told as well (2026-12-12; before, the record ended it only if a
    /// handshake had registered it, and wrote nothing otherwise). The session may exist: created elsewhere a
    /// moment ago, and shown by KV at another location, where a handshake with the same cookie can come after this
    /// logout, or overlap it. With the end in the record, that registration is refused. The record keeps the end
    /// until the session's expiry the cookie carries (Issue #322), or, for a cookie of the form of before, for as
    /// long as a session can last (`unseen_end_until_ms`), and keeps a bounded number of such ends for one user
    /// (`UNSEEN_ENDS_MAX`). `Err` (429) when the record has that many: the end was not recorded, and the caller must
    /// not answer that the session has ended.
    ///
    /// An ID with its logout marker (`cookie.logged_out`) is told as well (Issue #308; before, a logout sent again
    /// for it answered `Complete` without asking). The marker is written before the record is told, so the earlier
    /// logout may have ended without telling it, or the record may still miss a room's confirmation. It is told
    /// as the end of a session with a durable marker: the record ends it if it does not have it yet, and answers
    /// the state it has otherwise (a call that changes nothing writes nothing). Its expiry is the one the cookie
    /// carries, or, for a cookie of the form of before, the latest a session can last.
    async fn closing_of(&self, cookie: &CookieId) -> std::result::Result<Told, Reject> {
        // Tell the record even when this deployment has no room binding.
        let Some(hooks) = self.websockets else {
            return Ok((crate::Closing::Complete, None));
        };
        // The last moment at which the session could be used; for one KV did not show, the expiry the cookie
        // carries, or else the latest a session can last
        let (expires_ms, signed) = match (cookie.times, cookie.signed_expires_ms) {
            (Some((_, expires_ms)), _) => (expires_ms, false),
            (None, Some(signed_ms)) => (signed_ms, true),
            (None, None) => (crate::unseen_end_until_ms(now_ms()), false),
        };
        // A retry with a durable logout marker can finish notifying the record.
        let unseen = !cookie.stored && !cookie.logged_out;
        let (closing, value) = (hooks.session_ended)(
            &self.env,
            &cookie.tag,
            &cookie.id,
            expires_ms,
            unseen,
            signed,
        )
        .await;
        let Ok(closing) = closing else {
            // The ID is not logged: it may be a credential
            console_warn!(
                "session: logout with an ID KV does not show here: the record of this user's WebSocket connections already keeps {} ends of sessions KV did not show, and keeps no more. The end is not recorded, so the logout fails and the cookie is kept: it can be sent again (once KV shows the session here, its logout is not one of these). Retry when capacity becomes available",
                crate::registry::UNSEEN_ENDS_MAX
            );
            return Err(Reject::TooManyRequests);
        };
        Ok((
            closing,
            matches!(
                closing,
                crate::Closing::Pending | crate::Closing::Unrecorded
            )
            .then_some(crate::SessionDisconnect(value)),
        ))
    }

    /// Writes the marker a room reads for a session that has ended (`ended_ref_key`): what a room's own check of the
    /// session store closes the session's connections by, whether or not the record of the user's connections was
    /// told.
    async fn mark_for_rooms(&self, id: &str, ttl: u64) -> std::result::Result<(), Reject> {
        #[cfg(feature = "test-faults")]
        if self.marker_fault.get() == 1 {
            return Err(Reject::Internal(Error::RustError(
                "test fault: the marker for the rooms is not written".into(),
            )));
        }
        self.kv()?
            .put(&crate::ended_ref_key(&crate::session_ref(id)), "1")
            .map_err(kv_err)?
            .expiration_ttl(ttl)
            .execute()
            .await
            .map_err(kv_err)
    }

    /// Writes the retirement markers for an ID in strict order: `ended_ref_key` (when `for_rooms` is true), then the
    /// logout marker (`ended:<ID>`). Even if a concurrent settings save (`set`) writes the session back after deletion,
    /// the marker means it is not accepted (plan 7.3).
    ///
    /// `for_rooms`: the ID can have WebSocket connections (it is the cookie's, not one started in this request). On
    /// deployments with different bindings a room can still be active, so its marker is always
    /// written first. First, because a failure fails the logout: if the room's marker fails, nothing has changed
    /// and the logout can be sent again; if the logout marker fails after it, the session is still accepted and a
    /// room closes its connections, and the logout sent again writes both. The other order could leave a session
    /// the Gate refuses whose connections no room would ever learn of, with no cookie left to send the logout again.
    async fn write_retire_markers(
        &self,
        id: &str,
        for_rooms: bool,
    ) -> std::result::Result<(), Reject> {
        let kv = self.kv()?;
        let ttl = self
            .cookie
            .as_deref()
            .filter(|cookie| cookie.id == id && !cookie.stored)
            .and_then(|cookie| cookie.signed_expires_ms)
            .map_or_else(crate::marker_ttl_secs, |ms| {
                kv_ttl(ms / 1000).min(crate::marker_ttl_secs())
            });
        if for_rooms {
            self.mark_for_rooms(id, ttl).await?;
        }
        #[cfg(feature = "test-faults")]
        if self.marker_fault.get() == 2 {
            return Err(Reject::Internal(Error::RustError(
                "test fault: the logout marker is not written".into(),
            )));
        }
        kv.put(&crate::ended_key(id), "1")
            .map_err(kv_err)?
            .expiration_ttl(ttl)
            .execute()
            .await
            .map_err(kv_err)
    }

    /// Best-effort deletion of a stored session after its logout marker is placed. The deletion only frees the stored
    /// session (which KV drops at its expiry anyway), so a deletion that fails is logged and retirement still succeeds.
    /// Before 2026-11-29 it failed the logout (the cookie stayed in the browser) and a login that came with a live
    /// session's cookie. KV deletes have an allowance of their own (see `end`).
    async fn delete_stored_best_effort(&self, id: &str) {
        if let Err(e) = self.delete_stored(id).await {
            // The ID is not logged: it is the credential
            console_warn!("session: the logout marker is placed, but the stored session could not be deleted ({}); it stays until it expires and is not accepted", why_not_deleted(&e));
        }
    }

    /// Retires an ID: the logout markers, then the best-effort deletion of the stored session.
    async fn retire(&self, id: &str, for_rooms: bool) -> std::result::Result<(), Reject> {
        self.write_retire_markers(id, for_rooms).await?;
        self.delete_stored_best_effort(id).await;
        Ok(())
    }

    /// Deletes the stored session of an ID.
    async fn delete_stored(&self, id: &str) -> std::result::Result<(), Reject> {
        #[cfg(feature = "test-faults")]
        if self.marker_fault.get() == 3 {
            return Err(Reject::Internal(Error::RustError(
                "test fault: the stored session is not deleted".into(),
            )));
        }
        self.kv()?
            .delete(&crate::session_key(id))
            .await
            .map_err(kv_err)
    }

    /// Call on logout. Ends the cookie's ID and returns a Set-Cookie that deletes the cookie.
    /// KV writes and deletes are said to reach everywhere in about 60 seconds, but there is no guaranteed upper bound (plan 7.3).
    ///
    /// - An ID KV showed a session under is retired: the marker, then the deletion (`retire`). The marker is for a
    ///   settings save (`set`) running at the same time, which could write the deleted session back.
    /// - When KV has not yet shown the session, a verified cookie with an expiry gets both markers
    ///   for its remaining lifetime (at least 60 seconds). Legacy cookies without expiry require a
    ///   successful deletion instead. The room marker also reaches rooms on a different deployment.
    /// - If the key number is newer than this Worker knows, logout returns Unavailable without clearing
    ///   the cookie. Retry once the new session key has reached this Worker.
    /// - A failed marker write fails logout. After both writes, a failed deletion is logged and the
    ///   markers still apply. KV propagation can delay visibility at other locations.
    ///
    /// On a site with a WebSocket route, the session's connections are closed as well: the end is told to the record
    /// of the user's connections, which gives no new permission for the session and tells the rooms. This call
    /// answers nothing about that closing; [`SessionCtl::end_with_disconnect`] does. When the record does not answer
    /// (it is tried three times), the session is ended all the same and the log records the delivery failure if the
    /// markers were stored. The session's
    /// connections are then closed by their rooms' own check of the session store, before a room next sends to one
    /// (see `Unrecorded` at `end_with_disconnect`); a site that must know, or that wants them closed at once, calls
    /// `end_with_disconnect`, which answers `Unrecorded` then, with the value to call again with.
    pub async fn end(&self) -> std::result::Result<Cookie, Reject> {
        Ok(self.end_with_disconnect().await?.cookie)
    }

    /// `end`, with the state of the closing of the session's WebSocket connections in the answer.
    ///
    /// The end of the session and the closing are two things. `Ok` says that the session has ended: answer with
    /// `cookie`, whatever `closing` is. `closing` says what is known of the connections:
    ///
    /// - `Complete`: every room refuses pending handshakes for the session and has stopped sending to
    ///   and accepting messages from its connections. A socket may still be awaiting a close reply.
    /// - `Pending`: the session has ended and a room's confirmation is missing. A connection that was permitted
    ///   before can still be sent to until its room confirms or the session's expiry comes; no new one is
    ///   permitted. Hermet tries again by itself; `retry` is the value for trying from the site as well
    ///   ([`SessionCtl::retry_session_disconnect`]), in the same handler or from a queue's consumer.
    /// - `Unrecorded`: the session has ended, and the record of the user's connections is not known to have been
    ///   told: it could not be called, or did not answer, on each of Hermet's three tries within this call.
    ///   **It is not guaranteed that anything tries again** (the record goes on by itself only if it saved the
    ///   closing and its answer alone was lost): call [`SessionCtl::retry_session_disconnect`] with `retry` until
    ///   the answer is another one (from a queue's consumer, for example). Until the record has it, a connection
    ///   of the session is closed by its room's own check: before a room sends to a member's connection, or passes
    ///   on a message from it, it reads the session store if the session was last confirmed a minute ago or more.
    ///   That check has no fixed upper bound in time (KV names none for a write to be seen everywhere), so the
    ///   retry is what closes the connections promptly.
    ///
    /// On a site without a WebSocket route the answer is always `Complete`, unless the mode still keeps Hermet's two
    /// classes (`Worker::websockets`): a room can hold the connections of a route taken out of the manifest, so
    /// the record is told there as well.
    pub async fn end_with_disconnect(&self) -> std::result::Result<Ended, Reject> {
        // A session started in this request is ended too (its cookie was not sent yet, and must not become usable)
        let started = self.started.borrow().clone();
        if let Some(started) = started {
            self.retire(&started, false).await?;
            self.started.borrow_mut().take();
        }
        // A pending key applies only to the incoming cookie. It must not prevent retiring
        // a session we just issued in this handler.
        if let Some(number) = self.unchecked_key {
            if awaiting_key(
                number,
                newest_cookie_key(&self.env).ok().map(|(key, _)| key),
            ) {
                return Err(Reject::Unavailable);
            }
        }
        let (closing, retry) = match self.cookie.as_deref() {
            // The ID has its logout marker: the session has ended already, and nothing is written in KV. The record
            // is asked for the state of the closing (Issue #308): the earlier logout may have been cut short after
            // its markers, before the record was told, or a logout of the same session may be running beside this
            // one. The marker for the rooms was written before the logout marker, so a room's own check closes the
            // connections whatever the record answers
            Some(cookie) if cookie.logged_out => self.closing_of(cookie).await?,
            Some(cookie) if cookie.stored => match self.retire_cookie_id().await? {
                Some(told) => told,
                // `start` retired the ID earlier in this request: the record is asked for the state as it is now
                None => self.closing_of(cookie).await?,
            },
            Some(cookie) if cookie.signed_expires_ms.is_some() => {
                // Reserve space in the record first. A full record leaves the cookie retryable.
                let told = self.closing_of(cookie).await?;
                // A verified expiry bounds the markers before the session reaches this location.
                if !self.cookie_retired.get() {
                    self.retire(&cookie.id, true).await?;
                    self.cookie_retired.set(true);
                }
                told
            }
            Some(cookie) => {
                // An ID KV does not show. The record is told first, and the stored key is deleted last. A logout
                // that fails before the deletion has changed nothing in KV; one that fails at the deletion can have
                // left the marker for the rooms (below). Either can be sent again
                let told = self.closing_of(cookie).await?;
                // No signed expiry to bound the marker. The one case with a marker for the
                // rooms: the record did not answer. That is not decided by what a request carries, and without the
                // marker no room would learn of the end. If the marker cannot be written either, the end is
                // written nowhere a room or the record reads: the logout fails (2026-12-12; before, it was logged
                // and the logout succeeded). The cookie stays and the logout can be sent again
                if told.0 == crate::Closing::Unrecorded {
                    if let Err(e) = self
                        .mark_for_rooms(&cookie.id, crate::marker_ttl_secs())
                        .await
                    {
                        console_error!("session: logout with an ID KV does not show here: the record of the user's WebSocket connections did not answer, and the marker for the rooms could not be written either. The end of the session is written nowhere that closes a connection of it, so the logout fails and the cookie is kept: send the logout again");
                        return Err(e);
                    }
                }
                // The deletion is the one thing that ends a session KV does not show here: no logout marker is
                // stored for such an ID. If it fails, a session created elsewhere a moment ago is still accepted
                // where KV shows it, and answering that it has ended would be wrong: the logout fails, the cookie is
                // kept, and the logout can be sent again (2026-12-12; before, it was logged and the logout
                // succeeded). What was done above is not undone, and the caller is not told which it was: the
                // record may have the end (a room's confirmation can be missing, as with `Pending`), or, when the
                // record did not answer, the marker for the rooms is in KV and the record is not known to have the
                // end. So the session's connections can be closed while the session is still accepted. The logout
                // sent again tells the record again and deletes the key
                if let Err(e) = self.delete_stored(&cookie.id).await {
                    // The ID is not logged: it may be a credential
                    console_error!(
                        "session: logout with an ID KV does not show here: its key could not be deleted ({}). A session created elsewhere a moment ago would still be accepted, so the logout fails and the cookie is kept: send the logout again. On a site with WebSocket routes, the session's connections may be closed already",
                        why_not_deleted(&e)
                    );
                    return Err(e);
                }
                told
            }
            None => (crate::Closing::Complete, None),
        };
        Ok(Ended {
            cookie: Cookie::new(&crate::session::session_cookie(), "")
                .ok_or(Reject::BadRequest)?
                .max_age(0),
            closing,
            retry,
        })
    }

    /// Goes on with the closing of the WebSocket connections of a session that `end_with_disconnect` ended, from
    /// the value it gave with `Pending` or `Unrecorded`. It ends no session and closes no other session's connections: a session
    /// the member has made by logging in again is not touched.
    ///
    /// Answers the state now: `Complete`, `Pending` (try again later), or `ExpiredUnconfirmed`: the session's
    /// expiry has passed without a room's confirmation, so nothing is sent to its connections any more, and there
    /// is nothing left to do. `Unrecorded`: the record did not answer this time either (three tries), so call
    /// again later. `Reject::BadRequest` for text that is not such a value.
    pub async fn retry_session_disconnect(
        &self,
        value: &crate::SessionDisconnect,
    ) -> std::result::Result<crate::Closing, Reject> {
        let Some(hooks) = self.websockets else {
            return Ok(crate::Closing::Complete);
        };
        (hooks.session_retry)(&self.env, value.as_str())
            .await
            .ok_or(Reject::BadRequest)
    }

    /// Changes a setting of the current session (D28). `Reject::Login` if not logged in.
    /// The expiry is not extended (it stays as at login, aligned with the cookie Max-Age).
    ///
    /// Adds just this key to the settings re-read from KV and writes them back. KV has no conditional writes, so
    /// if called at the same time as another settings save, one of the changes can be lost (the overlap is narrow but not zero).
    /// If a write-back overlaps with a logout, the logout marker means that ID is not accepted (`retire`).
    ///
    /// **Not after `start` in the same request: give the values to `start`.** `start` has just written the new session,
    /// and KV takes one write a second to a key, so a second write here would be refused in production (429) with the
    /// session already stored; the local KV of `hermet dev` has no such limit and would let it pass. So this is refused
    /// everywhere, as a 500 whose log line says what to write: `start(user, member, &[(key, value)])` stores the values
    /// in its one write. (Until 2026-11-30 it answered 401 to a guest and wrote to the retired session for someone
    /// logged in.) After `end`, or a `start` that failed, there is no session: `Reject::Login`.
    pub async fn set(&self, key: &str, value: &str) -> std::result::Result<(), Reject> {
        let id = match crate::set_target(self.started.borrow().is_some(), self.cookie_retired.get(), self.cookie.as_deref().map(|cookie| cookie.id.as_str()), self.current.is_some()) {
            Ok(id) => id,
            Err(crate::SetRefused::AfterStart) => {
                return Err(Reject::Internal(Error::RustError(format!(
                    "sessions().set({key:?}, …) was called after sessions().start(…) in the same request. Give the session its first values in start: start(user, member, &[({key:?}, value)]). (KV takes one write a second to a key; start has just made it)"
                ))))
            }
            Err(crate::SetRefused::NotLoggedIn) => return Err(Reject::Login),
        };
        let text = self
            .kv()?
            .get(&crate::session_key(id))
            .text()
            .await
            .map_err(kv_err)?;
        let mut stored = text
            .and_then(|t| serde_json::from_str::<StoredSession>(&t).ok())
            .ok_or(Reject::Login)?;
        // Do not write if the value did not change (KV allows one write per second to the same key, so rapid clicks do not use up the quota)
        if stored.values.iter().any(|(k, v)| k == key && v == value) {
            return Ok(());
        }
        stored.values.retain(|(k, _)| k != key);
        stored.values.push((key.to_string(), value.to_string()));
        self.save(id, &stored).await
    }

    /// Revokes all of a user's sessions (D37). Call it when the member type changes, a subscription ends, or an account is suspended.
    /// `Member` is a copy taken at login, so without this call the old member type keeps passing `only_for` until expiry.
    ///
    /// Places a marker for the user meaning "sessions created before this time are invalid". The Gate reads this marker every time it reads a session.
    /// A design that kept a list of sessions was dropped: logging in at another data center before the KV write arrived left a session
    /// off the list that could not be revoked (found in production, 2026-11-16).
    /// Until the KV write reaches everywhere, other data centers may still let it through.
    ///
    /// Sessions created in the same millisecond are revoked too (`created <= marker`). Only a session `start`ed afterwards within this request
    /// is created with a time after the marker, so it is not revoked (for logging back in after changing a password or plan).
    /// Clocks at other locations can differ by a few milliseconds, so a session created elsewhere at almost the same time can go either way.
    ///
    /// **Where the Worker has the record** (a mode with `Worker::websockets`, or with `Worker::revocation_record`),
    /// the revocation goes through the user's record, a Durable Object, and the record alone writes the marker:
    /// it keeps the user's latest time of revocation, which does not go back, and writes it one write at a time.
    /// So when two revocations of a user overlap, the marker ends at the later time, whichever call's write
    /// arrives last. `Ok` says that the session store holds a time at or after this call's. An error says that it
    /// is not known to: KV refused the write for its rate (429), the write failed, or the record did not answer
    /// (three tries). Call again. The record may have the revocation all the same, and then writes the marker again
    /// by itself (its alarm, from 2 seconds on), so a call that answered an error can still take effect.
    ///
    /// Where the Worker has no record, this call writes the marker itself, and KV keeps the write that arrives
    /// last: of two revocations that overlap, the earlier time can be the one that stays.
    ///
    /// On a site with a WebSocket route, the connections of the sessions this ends are closed as well, through the
    /// same record. This call answers nothing about that closing; [`SessionCtl::revoke_user_with_disconnect`] does.
    pub async fn revoke_user(&self, user: &crate::User) -> std::result::Result<(), Reject> {
        let at = now_ms();
        if let Some(hooks) = self.websockets {
            match (hooks.user_revoked)(&self.env, &user.id, None, at).await {
                crate::members::Told::Done(revoked) => return self.revoked_by_record(user, &revoked, None).await,
                crate::members::Told::Unbound => console_warn!("session: revoke_user: this Worker has no binding to the record of the user's revocations and WebSocket connections; the sessions are revoked by a write of this call's own, which is in no order with another revocation's, and open connections stay until their rooms check the session store themselves, or their expiry"),
                crate::members::Told::Refused(refused) => {
                    return Err(Reject::Internal(Error::RustError(format!("revoke_user: the record of the user's revocations refused the operation ({refused}). This call revoked no session"))))
                }
                crate::members::Told::Unreachable(e) => {
                    return Err(Reject::Internal(Error::RustError(format!(
                        "revoke_user: the record of the user's revocations did not answer in {} tries ({e}). The record alone writes the user's time of revocation to the session store, so this call wrote none: the sessions are not known to be revoked. The record may have the revocation if only its answer was lost, and then writes the time by itself. Call again",
                        crate::members::TELL_TRIES
                    ))))
                }
            }
        }
        self.mark_revoked(user, at, None).await
    }

    /// What the Gate does with the record's answer to a revocation. `unless_from`: for a record that left the write
    /// to the Gate, see [`SessionCtl::mark_revoked`].
    async fn revoked_by_record(
        &self,
        user: &crate::User,
        revoked: &crate::members::RevokedAt,
        unless_from: Option<u64>,
    ) -> std::result::Result<(), Reject> {
        match revoked.store {
            Some(crate::members::Stored::Stored) => {
                self.revoked.borrow_mut().push((user.id.clone(), revoked.latest_ms));
                Ok(())
            }
            Some(crate::members::Stored::Limited) => {
                console_warn!("session: revoke_user: the session store did not take the user's time of revocation for its rate (KV takes one write a second to a key). The record of the user's revocations has the time and writes it again by itself");
                Err(Reject::TooManyRequests)
            }
            Some(crate::members::Stored::Failed) => Err(Reject::Internal(Error::RustError(
                "revoke_user: the record of the user's revocations has the revocation, and its write of the time to the session store failed (the record's log line says why). The sessions are not known to be revoked yet. The record writes the time again by itself; call again to learn that it is written".into(),
            ))),
            // The record's object runs a version from before the record wrote the session store (a deploy is under
            // way): this call writes the time the record answered, as that version's Gate does. That write is in
            // no order with another revocation's
            None => self.mark_revoked(user, revoked.latest_ms, unless_from).await,
        }
    }

    /// Places the marker "this user's sessions created at or before `at` are invalid", from the Gate: where the
    /// Worker has no record of the user's revocations, or the record left the write to the Gate. `unless_from`:
    /// reads the marker first and leaves one that says this time or a later one (a call under an operation ID that
    /// may be a retry: KV takes one write a second to a key, and the first call's time is to stay).
    async fn mark_revoked(
        &self,
        user: &crate::User,
        at: u64,
        unless_from: Option<u64>,
    ) -> std::result::Result<(), Reject> {
        let key = crate::revoked_key(&crate::user_tag(&user.id));
        let kv = self.kv()?;
        let there = match unless_from {
            Some(from) => kv
                .get(&key)
                .text()
                .await
                .map_err(kv_err)?
                .is_some_and(|marker| marker.trim().parse::<u64>().is_ok_and(|have| have >= from)),
            None => false,
        };
        if !there {
            kv.put(&key, at.to_string())
                .map_err(kv_err)?
                .expiration_ttl(crate::marker_ttl_secs())
                .execute()
                .await
                .map_err(kv_err)?;
        }
        self.revoked.borrow_mut().push((user.id.clone(), at));
        Ok(())
    }

    /// `revoke_user`, with the state of the closing of the WebSocket connections in the answer, under an operation
    /// ID.
    ///
    /// `Ok` says that the user's sessions are revoked. `closing` says what is known of their connections, with the
    /// meaning it has in [`SessionCtl::end_with_disconnect`]; `operation` is the ID the revocation ran under. An
    /// error says that the revocation is not known to have been done: call again under the same ID.
    ///
    /// **A retry is a call under the same operation ID**, not a second revocation. The first call fixes the time of
    /// the revocation; a call under the same ID goes on with the closing and keeps that time, so a session the
    /// member has made by logging in again since stays valid and its connections stay open. A caller that passes
    /// `None` is given an ID in the answer and can retry a `Pending` with it. A caller that must be able to retry
    /// when the whole answer was lost makes the ID first ([`crate::OperationId::generate`]) and saves it.
    ///
    /// **Where the Worker has the record** (a mode with `Worker::websockets`, also one whose routes are stopped
    /// with `WebSockets::DisabledKeepData`, or with `Worker::revocation_record`), the record keeps the operation
    /// and its time, and writes the user's latest time of revocation to the session store itself, as for
    /// [`SessionCtl::revoke_user`]. The record is tried up to three times within the call, each time with the same
    /// ID and the same time, so a try does not move the revocation. When none is answered the call answers the
    /// error, also where the record saved the revocation and only its answer was lost: the call under the same ID
    /// then finds it. A Worker that has the record and no room answers `Complete`.
    ///
    /// **Where the Worker has no record**, nothing keeps the operation. The call reads the user's marker first: one
    /// at or after the time in the ID (an ID is a UUIDv7, and carries the time it was made) is left as it is, and
    /// otherwise the marker is written with the time of this call. So a call again under the same ID, where KV
    /// shows the first call's marker, changes nothing. That is as far as it goes: KV can show the marker at another
    /// location up to a minute later (it names no bound), and a call again that does not see it writes its own
    /// time, which also ends a session the member has started since. Only a Worker with the record keeps the time
    /// of the first call whatever KV shows. The marker that is left can also be another revocation's, made after
    /// the ID: it ends every session from before it, and a session made after it is not ended by this call, so on
    /// such a Worker the ID is made when the revocation is decided, not earlier. An ID past its 24 hours is refused,
    /// as the record refuses it. An ID whose time is ahead of this call's is refused here whatever the distance
    /// (the record accepts 60 seconds): the call writes its own time, and with an ID ahead of it the marker would
    /// be before the ID's time, so a call again would not find it and would write a new one. An ID made on a
    /// machine whose clock is ahead is therefore refused for that moment: call again. The answer is `Complete` on
    /// a site without a WebSocket route, and `Unrecorded` where the manifest has a route and the Worker has no
    /// binding to the record.
    pub async fn revoke_user_with_disconnect(
        &self,
        user: &crate::User,
        operation: Option<&crate::OperationId>,
    ) -> std::result::Result<Revoked, RevokeError> {
        let operation = match operation {
            Some(operation) => operation.clone(),
            None => crate::OperationId::generate()
                .map_err(|e| RevokeError::Failed(Reject::Internal(e)))?,
        };
        let at = now_ms();
        let closing = match self.websockets {
            None => crate::Closing::Complete,
            Some(hooks) => match (hooks.user_revoked)(&self.env, &user.id, Some(operation.as_str()), at).await {
                crate::members::Told::Done(revoked) => {
                    self.revoked_by_record(user, &revoked, Some(revoked.latest_ms)).await.map_err(RevokeError::Failed)?;
                    return Ok(Revoked { closing: revoked.closing, operation });
                }
                crate::members::Told::Unbound => crate::Closing::Unrecorded,
                crate::members::Told::Refused(refused) => return Err(RevokeError::Operation(refused)),
                crate::members::Told::Unreachable(e) => {
                    return Err(RevokeError::Failed(Reject::Internal(Error::RustError(format!("revoke_user_with_disconnect: the record of the user's revocations did not answer in {} tries ({e}). This call revoked no session; the record may have fixed the revocation if only its answer was lost. Call again under the same operation ID", crate::members::TELL_TRIES)))))
                }
            },
        };
        // No record: the time in the ID stands for the operation. A marker from it on is the first call's, or a
        // later revocation's, and stays. That holds only for an ID whose time is not ahead of this call's: the
        // call writes its own time, which has to be at or after the ID's
        let from = crate::registry::operation_time_without_record(operation.as_str(), at)
            .map_err(RevokeError::Operation)?;
        self.mark_revoked(user, at, Some(from))
            .await
            .map_err(RevokeError::Failed)?;
        Ok(Revoked { closing, operation })
    }
}

/// Deletes a retired session and tells the connection record at the same time: the answer of the record, once both are
/// done.
async fn delete_and_tell<T>(delete: impl Future<Output = ()>, tell: impl Future<Output = T>) -> T {
    futures_util::future::join(delete, tell).await.1
}

/// What the record of the user's connections answered about the closing of a session's WebSocket connections: the
/// state, and while it is `Pending` or `Unrecorded` the value that goes on with it.
type Told = (crate::Closing, Option<crate::SessionDisconnect>);

/// What `start_with_disconnect` answers: the new session is stored, and the one it replaced has ended.
#[derive(Debug)]
pub struct Started {
    /// The Set-Cookie of the new session: the answer to the login carries it, whatever `closing` is
    pub cookie: Cookie,
    /// The state of the closing of the WebSocket connections of the session this login replaced. `Complete` when
    /// it replaced none
    pub closing: crate::Closing,
    /// With `Pending` and with `Unrecorded`: the value that goes on with the closing (`retry_session_disconnect`).
    /// With `Unrecorded` the site has to use it: nothing else is guaranteed to reach the record
    pub retry: Option<crate::SessionDisconnect>,
}

/// What `end_with_disconnect` answers: the session has ended.
#[derive(Debug)]
pub struct Ended {
    /// The Set-Cookie that deletes the session's cookie: the answer to the member's logout carries it, whatever
    /// `closing` is
    pub cookie: Cookie,
    /// The state of the closing of the session's WebSocket connections
    pub closing: crate::Closing,
    /// With `Pending` and with `Unrecorded`: the value that goes on with the closing (`retry_session_disconnect`).
    /// With `Unrecorded` the site has to use it: nothing else is guaranteed to reach the record
    pub retry: Option<crate::SessionDisconnect>,
}

/// What `revoke_user_with_disconnect` answers: the user's sessions are revoked.
#[derive(Debug)]
pub struct Revoked {
    /// The state of the closing of the WebSocket connections of the sessions the revocation ended
    pub closing: crate::Closing,
    /// The operation ID the revocation ran under: the caller's, or the one made for a caller that passed none
    pub operation: crate::OperationId,
}

/// Why `revoke_user_with_disconnect` did not answer that the sessions are revoked.
#[derive(Debug)]
pub enum RevokeError {
    /// The operation ID was not accepted: it is not of now, it is past its 24 hours, or it named another operation
    /// of this user before. Nothing was revoked by this call
    Operation(crate::OperationRefused),
    /// The record of the user's connections or the session store failed. Call again under the same operation ID
    Failed(Reject),
}

impl std::fmt::Display for RevokeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RevokeError::Operation(e) => e.fmt(f),
            RevokeError::Failed(_) => f.write_str("the revocation failed"),
        }
    }
}

impl From<RevokeError> for Reject {
    fn from(e: RevokeError) -> Self {
        match e {
            RevokeError::Operation(refused) => Reject::Internal(Error::RustError(format!(
                "revoke_user_with_disconnect: {refused}"
            ))),
            RevokeError::Failed(reject) => reject,
        }
    }
}

/// Why a deletion in the session store failed, for the log, from what `kv_err` made of the failure.
fn why_not_deleted(e: &Reject) -> String {
    match e {
        Reject::Internal(e) => e.to_string(),
        _ => "KV refused it for its rate: 429".to_string(),
    }
}

fn kv_err(e: impl std::fmt::Display) -> Reject {
    let message = e.to_string();
    // KV refused due to the rate limit (one write per second to the same key). Return 429, not 500.
    // The status is looked for as a number of its own: "429" inside a longer number (a request ID, a byte count, a
    // time such as …1429…) is another failure, which must stay a 500 and be logged as an error (2026-11-30)
    if crate::names_status_429(&message) {
        console_warn!("session store: {message}");
        return Reject::TooManyRequests;
    }
    Reject::Internal(Error::RustError(message))
}

/// What the contexts of the GET entry points hold: [`context::ServerIsland`], [`context::ApiGet`], [`context::LoggedInApiGet`] and
/// [`context::WebSocket`] (split out of `Deps` 2026-11-21 after review; Hermet's own since #317: a site has the contexts).
///
/// It has `bindings()`, `shared()`, `cookie()`, and `login_url()`, and no way to `Deps`.
/// There is no session control (`sessions()`) and no shared cache purge (`purge()`). A GET arrives even when a logged-in user just follows
/// a link on another site (the session cookie is `SameSite=Lax`, so it is sent on top-level navigation).
/// They cannot be called, by type, so that merely opening a link cannot log out, revoke, or purge (which is rate limited).
///
/// Writes to D1 and KV are not blocked by type. Recording the fact that a page was opened (browsing history etc.) can go in a GET.
/// Operations that need the user's intent, such as purchases, contract changes, or granting permissions, go in a form or `Api::post`.
/// The logged-in user is read from the context's `session()`.
#[derive(Clone)]
pub(crate) struct GetDeps {
    bindings: Bindings,
    cookie_header: Option<String>,
    login_url: Option<Url>,
    /// For a Server Island ([`context::ServerIsland::identity`]): who Cloudflare Access let in to the page, or to the form
    /// that shows it again. `None` everywhere else
    access: Option<std::rc::Rc<crate::AccessIdentity>>,
}

impl GetDeps {
    /// For the function of a WebSocket route, which receives what a GET handler receives.
    pub(crate) fn new(bindings: Bindings, cookie_header: Option<String>) -> Self {
        GetDeps {
            bindings,
            cookie_header,
            login_url: None,
            access: None,
        }
    }

    /// Where to send the visitor for login. The current page's path and query go into `?next=` (the same form as when `only_for` sends a guest).
    /// `None` when `App::guest_redirect` is not set, and on the login page itself (2026-11-21. Before, `Deps` had it too,
    /// but only Islands have a value, so it is only here now).
    pub(crate) fn login_url(&self) -> Option<&Url> {
        self.login_url.as_ref()
    }

    pub(crate) fn identity(&self) -> Option<&crate::AccessIdentity> {
        self.access.as_deref()
    }

    /// The site's D1, KV, secrets, and variables (same as `Deps::bindings`).
    pub(crate) fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    /// Reads shared data (read-only).
    pub(crate) fn shared(&self) -> Shared {
        self.bindings.shared()
    }

    /// A request cookie value (a cart, etc.). Login state is decided from the session.
    pub(crate) fn cookie(&self, name: &str) -> Option<String> {
        self.cookie_header
            .as_deref()
            .and_then(|h| cookie_value(h, name))
            .map(str::to_string)
    }
}

/// The entry point to application data (runs only in the Gate). Forms and `Api::post` have it as part of their context
/// ([`context::Form`], [`context::ApiPost`]). What a GET entry point may do is less: [`context::ApiGet`] and the others.
#[derive(Clone)]
pub struct Deps {
    bindings: Bindings,
    cookie_header: Option<String>,
    shared_renderer: Fetcher,
    sessions: SessionCtl,
    /// The purge queue D1 (`App::purge_queue`)
    queue: Option<&'static str>,
    /// The connecting IP (`cf-connecting-ip`), for the counts Hermet keeps per client (wrong login codes)
    ip: Option<String>,
    /// Who Cloudflare Access authenticated, for a handler at [`cloudflare_access`] alone, which takes it out
    access: Option<std::rc::Rc<crate::AccessIdentity>>,
}

impl Deps {
    /// The site's D1, KV, secrets, and variables.
    pub fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    /// A room of a WebSocket route, to send to: `deps.room(routes::CHAT, "lobby").send(&notice).await`. The route is
    /// named with its typed constant, so a message of another type than the route's `FromHandler` does not compile.
    /// The message arrives at the route's `from_handler` callback, in the room ([`crate::RoomCall::send`]).
    ///
    /// Sending is a side effect, so it is here and on `context::Webhook`, `context::Queue`, `context::IncomingEmail` and `context::Cron`, and not on `GetDeps`.
    pub fn room<B: 'static, H: 'static, S: 'static>(
        &self,
        route: crate::WebSocketRoute<B, H, S>,
        room: &str,
    ) -> crate::RoomCall<H> {
        crate::websocket::room_call(&self.bindings.env, self.bindings.websockets, route, room)
    }

    /// Starts and ends sessions and changes settings (plan 7.3, D9, D28).
    pub fn sessions(&self) -> &SessionCtl {
        &self.sessions
    }

    /// The binding that sends email (Cloudflare Email Service), declared in `cloudflare.rs` with `bindings::send_email()`.
    /// `name`: the typed constant (`hermet::bindings!()`) or a plain name. A constant of another kind does not compile.
    ///
    /// The message is built and sent with the workers-rs types as they are:
    /// `SendEmailBuilder::builder(from, to, subject).text(..).build()`, then `send_with_builder(&message).await`.
    /// A refused message is an error with Cloudflare's `code` (`E_RECIPIENT_NOT_ALLOWED`, `E_VALIDATION_ERROR`, ...).
    ///
    /// Here, on `context::Webhook`, on `context::Queue`, on `context::IncomingEmail` and on `context::Cron` only. What pages, Server Islands and `Api::get` receive has no `email`: a cached page is rendered
    /// once and served many times, and a GET arrives when someone merely follows a link.
    pub fn email(&self, name: impl crate::BindingName<crate::Email>) -> Result<SendEmail> {
        self.bindings.email(name.binding_name())
    }

    /// The binding that sends to a queue (Cloudflare Queues), declared in `cloudflare.rs` with `bindings::queue()`:
    /// `deps.queue(bindings::JOBS)?.send(&Notify { post_id }).await?`. The response does not wait for the work; the
    /// consumer (`App::consumer`) does it afterwards, and Cloudflare delivers the message again when it fails.
    /// `name`: the typed constant (`hermet::bindings!`), which carries the type of the queue's messages. A plain name
    /// or a constant of another kind does not compile.
    ///
    /// What it returns sends that type and no other, as JSON ([`crate::QueueSender`]).
    ///
    /// Here, on `context::Webhook`, on `context::Cron`, on `context::IncomingEmail` and on `context::Queue` only. What pages, Server Islands and `Api::get` receive has
    /// no `queue`, for the reason it has no `email`: a cached page is rendered once and served many times, and a GET
    /// arrives when someone merely follows a link.
    pub fn queue<T>(&self, name: crate::Queue<T>) -> Result<crate::QueueSender<T>> {
        self.bindings.queue(name)
    }

    /// The binding that calls a model (Cloudflare Workers AI), declared in `cloudflare.rs` with `bindings::ai()`:
    /// `deps.ai(bindings::AI)?.run("@cf/…", &input).await?`. `name`: the typed constant (`hermet::bindings!`) or a plain
    /// name. A constant of another kind does not compile.
    ///
    /// What it returns is the workers-rs [`worker::Ai`] as it is: `run` (JSON in, a value of the caller's type out) and
    /// `run_bytes` (a stream of bytes out). Hermet knows no model and no model's types. Cloudflare bills what a call
    /// uses, and a refused call is an error with Cloudflare's code in its text. On `hermet dev` no model is called: the
    /// answers are the ones the site wrote in `dev/ai.json`.
    ///
    /// Here, on `context::Webhook`, on `context::ProgramApi`, on `context::Queue`, on `context::IncomingEmail` and on
    /// `context::Cron` only. What pages, Server Islands and `Api::get` receive has no `ai`: a GET arrives when someone merely follows a link, and
    /// the HTML served to everyone stays apart from inference.
    pub fn ai(&self, name: impl crate::BindingName<crate::Ai>) -> Result<worker::Ai> {
        self.bindings.ai(name.binding_name())
    }

    /// Counts this call against a Rate Limiting binding under `key`, and refuses with 429 (`Reject::TooManyRequests`)
    /// when the binding says the key is over its limit: `deps.limit(LOGIN, &email).await?`. For a key that is known only
    /// once the body is read, such as the account typed into a login form. A limit at the entrance of a form or an
    /// API is declared on the route instead (`Form::limit`, `Api::limit`).
    ///
    /// The key is used as written: two routes that call the same binding with the same key share one count.
    /// Cloudflare counts approximately and per location, so more calls than the limit can pass: this slows down
    /// repeated tries, and does not hold a number. If the binding is there and fails to answer, the call passes and the
    /// error is logged. A name that is not a Rate Limiting binding of the Worker is `Reject::Internal` (500).
    pub async fn limit(
        &self,
        name: impl crate::BindingName<crate::RateLimit>,
        key: &str,
    ) -> std::result::Result<(), Reject> {
        let name = name.binding_name();
        self.bindings.check(name).map_err(Reject::Internal)?;
        match brake_passes(&self.bindings.env, name, key).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(Reject::TooManyRequests),
            Err(e) => Err(Reject::Internal(e)),
        }
    }

    /// Counts this call against an exact limit under `key`, in the site's D1, and refuses with 429 and `Retry-After`
    /// (`Reject::RetryAfter`, the seconds to the end of the window) when the window's number is used up:
    /// `deps.limit_exact(Limit::exact(DB, 10, Per::Hour), &to).await?`. Call it after the input is checked and just
    /// before the work the number is there to hold (the email, the write), so that a request answered with 422 does
    /// not use up a place. A limit at the entrance of a form or an API is declared on the route instead
    /// (`Form::limit`, `Api::limit`).
    ///
    /// Site keys are separate from route and login counts. Two routes that call with the same database, window
    /// length and key share one count. The count is exact: the statement that checks it is the one that adds to it.
    /// The database needs the table `hermet::LIMITS_TABLE_SQL`, from the site's migrations. If D1 fails (the table is
    /// missing, say), the call is refused with 503 (`Reject::Unavailable`) and the reason goes to the log: a limit
    /// that cannot be counted does not let the request pass.
    pub async fn limit_exact(
        &self,
        exact: crate::Exact,
        key: &str,
    ) -> std::result::Result<(), Reject> {
        self.count_exact(exact, crate::limit::Source::Site, key)
            .await
    }

    async fn count_exact(
        &self,
        exact: crate::Exact,
        source: crate::limit::Source,
        key: &str,
    ) -> std::result::Result<(), Reject> {
        let name = exact.db().name();
        self.bindings.check(name).map_err(Reject::Internal)?;
        match exact_passes(&self.bindings.env, exact, source, key).await {
            Ok(None) => Ok(()),
            Ok(Some(seconds)) => Err(Reject::RetryAfter(seconds)),
            Err(e) => {
                console_error!("the exact limit in {name} cannot be counted: {e}");
                Err(Reject::Unavailable)
            }
        }
    }

    /// Reads shared data (read-only). For a Server Island showing product names, a handler checking stock, and so on.
    pub fn shared(&self) -> Shared {
        self.bindings.shared()
    }

    /// A request cookie value. Read it when cookies are used to store data (such as the sample's cart).
    /// Not for authentication (who the person is and which member type is decided by App::session).
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.cookie_header
            .as_deref()
            .and_then(|h| cookie_value(h, name))
            .map(str::to_string)
    }

    /// Purges the Shared Renderer cache (plan 7.4). Purge only affects the cache of the entrypoint that calls it, so
    /// it asks the Shared Renderer with `POST /__hermet/purge`.
    ///
    /// Purge is rate limited (5 per minute, with up to 25 that can accumulate). Being refused by the limit does not make the handler fail.
    /// If `App::purge_queue` is declared, whatever could not be purged is queued and `Queued` is returned (the scheduled job purges it later).
    /// Things are queued when refused by the limit, when communication with the Shared Renderer or Cloudflare fails, or on an unexpected response.
    /// If the request is invalid (`Reject::BadRequest`), it would never succeed, so it is not queued and an error is returned.
    /// Without a queue, the limit returns `RateLimited` and failures are returned as errors.
    /// Local wrangler dev has no purge, so it returns `Skipped`.
    pub async fn purge(&self, items: &[Purge]) -> std::result::Result<PurgeOutcome, Reject> {
        // Nothing to purge, nothing to do (same as the scheduled job's purge_later. 2026-11-18)
        if items.is_empty() {
            return Ok(PurgeOutcome::Done);
        }
        // If even one target cannot be requested, it would never succeed, so refuse without sending (noticing it in a later batch would purge only the earlier batches)
        if !items.iter().all(Purge::valid) {
            return Err(Reject::BadRequest);
        }
        // Purging everything takes one request
        // Each target once, before the split: the same URL in two batches would be sent twice (Issue #302: a page purged
        // in each language and in one of them, or a URL written with and without its / at the end)
        let items = if items.contains(&Purge::Everything) {
            vec![Purge::Everything]
        } else {
            crate::cache::distinct_purges(items)
        };
        let items = &items[..];
        // One request can carry up to 100 targets, and the body up to the Shared Renderer's limit. Split by both
        // (before, it split by count only, so with many long prefixes the body exceeded 64 KiB and the Shared Renderer refused with 413. 2026-11-18)
        let mut outcome = PurgeOutcome::Done;
        for range in crate::purge_batches(items) {
            let result = purge_via(&self.shared_renderer, &items[range.clone()]).await;
            let failed = match &result {
                Ok(PurgeOutcome::Done) => false,
                Ok(PurgeOutcome::Skipped) => {
                    outcome = PurgeOutcome::Skipped;
                    false
                }
                Ok(PurgeOutcome::RateLimited(_)) => true,
                Err(Reject::Internal(e)) => {
                    console_warn!("purge failed: {e}");
                    true
                }
                Err(_) => return result,
                Ok(PurgeOutcome::Queued) => false,
            };
            if failed {
                // The rest (including this batch) is queued if there is a queue. Otherwise returned as is
                let Some(db) = self.queue else { return result };
                enqueue(&self.bindings.env, db, &items[range.start..]).await?;
                return Ok(PurgeOutcome::Queued);
            }
        }
        Ok(outcome)
    }
}

/// Asks the Shared Renderer to purge.
async fn purge_via(
    shared_renderer: &Fetcher,
    items: &[Purge],
) -> std::result::Result<PurgeOutcome, Reject> {
    let body = purge_body(items).ok_or(Reject::BadRequest)?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_body(Some(body.into()));
    let req = Request::new_with_init(&format!("{SHARED_RENDERER_ORIGIN}{PURGE_PATH}"), &init)?;
    let mut res = shared_renderer.fetch_request(req).await?;
    let text = res.text().await?;
    let result: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| Reject::Internal(Error::RustError(e.to_string())))?;
    if result.get("available") == Some(&serde_json::Value::Bool(false)) {
        console_warn!("purge skipped: cache.purge is not available here (wrangler dev)");
        return Ok(PurgeOutcome::Skipped);
    }
    if res.status_code() == 200 && result.get("success") == Some(&serde_json::Value::Bool(true)) {
        return Ok(PurgeOutcome::Done);
    }
    if crate::purge_rate_limited(&text) {
        console_warn!("purge rate limited: {text}");
        return Ok(PurgeOutcome::RateLimited(text));
    }
    Err(Reject::Internal(Error::RustError(format!(
        "purge failed: {text}"
    ))))
}

/// Adds to the purge queue (plan 7.4, D38). The table is written only by Hermet, so this is not a write by site code to shared data.
pub(crate) async fn enqueue(
    env: &Env,
    db: &str,
    items: &[Purge],
) -> std::result::Result<(), Reject> {
    let d1 = env.d1(db)?;
    // Nothing to purge: succeed without doing anything (so the site's scheduled job can call it with nothing when nothing changed)
    if items.is_empty() {
        return Ok(());
    }
    // Write only if everything becomes a row. If even one cannot, refuse without writing (so it never looks queued while nothing remains)
    // Deduplicate only this submission. A later call can describe a newer change.
    let items = crate::cache::distinct_purges(items);
    let rows: Vec<(&str, String)> = items.iter().filter_map(Purge::to_row).collect();
    if rows.len() != items.len() {
        return Err(Reject::BadRequest);
    }
    let insert = |rows: &[(&str, String)]| -> Result<Vec<D1PreparedStatement>> {
        rows.iter()
            .map(|(kind, value)| {
                d1.prepare(format!(
                    "INSERT INTO {} (kind, value) VALUES (?, ?)",
                    crate::PURGE_QUEUE_TABLE
                ))
                .bind(&[(*kind).into(), value.as_str().into()])
            })
            .collect()
    };
    match d1.batch(insert(&rows)?).await {
        Ok(_) => Ok(()),
        // The table has the old shape (kind does not allow 'everything'): only the purge-everything row was refused, and the whole batch was rolled back.
        // Write the other rows again (so they go in as in the previous version), and clearly return an error saying the purge-everything target was not queued
        Err(e)
            if e.to_string().contains("CHECK") && rows.iter().any(|(k, _)| *k == "everything") =>
        {
            let rest: Vec<(&str, String)> = rows
                .iter()
                .filter(|(k, _)| *k != "everything")
                .cloned()
                .collect();
            if !rest.is_empty() {
                d1.batch(insert(&rest)?).await?;
            }
            Err(Reject::Internal(Error::RustError(format!(
                "{} has the old schema and cannot store a purge-everything entry. Recreate the table (PURGE_QUEUE_SCHEMA; for the shop sample, db/migrate-2026-11-18-purge-queue-everything.sql). The other {} entries were queued",
                crate::PURGE_QUEUE_TABLE,
                rest.len()
            ))))
        }
        Err(e) => Err(e.into()),
    }
}

/// Purge requests used per scheduled run (of the limit of 5 per minute, 1 is left for handlers).
const QUEUE_CALLS_PER_RUN: usize = 4;
/// Rows read per batch (one purge holds at most this many; it can be fewer depending on body size).
const QUEUE_BATCH: usize = crate::PURGE_ITEMS_PER_CALL;
/// When the queue grows beyond this, purge the whole Shared Renderer cache instead of page by page.
const QUEUE_EVERYTHING_OVER: u64 = 1000;

#[derive(serde::Deserialize)]
struct QueueRow {
    id: i64,
    kind: String,
    value: String,
}

#[derive(serde::Deserialize)]
struct QueueCount {
    n: u64,
    max_id: Option<i64>,
    /// Number of purge-everything rows (kind = 'everything')
    #[serde(default)]
    everything: u64,
}

/// Processes the queue. Records are deleted only after the purge is accepted. If it is refused, fails, or stops partway,
/// the records remain and the next scheduled run retries (purge gives the same result however many times it runs, so purging twice is fine).
async fn drain_queue(env: &Env, db: &str, shared_renderer: &Fetcher) -> Result<String> {
    let d1 = env.d1(db)?;
    let table = crate::PURGE_QUEUE_TABLE;
    let count: QueueCount = d1
        .prepare(format!("SELECT count(*) AS n, max(id) AS max_id, coalesce(sum(kind = 'everything'), 0) AS everything FROM {table}"))
        .first(None)
        .await?
        .unwrap_or(QueueCount { n: 0, max_id: None, everything: 0 });
    if count.n == 0 {
        return Ok("queue: empty".into());
    }
    // If it has grown too long or there is a purge-everything row, purge everything
    if count.n > QUEUE_EVERYTHING_OVER || count.everything > 0 {
        return purge_everything_and_clear(&d1, shared_renderer, count.n).await;
    }
    let mut done = 0;
    for _ in 0..QUEUE_CALLS_PER_RUN {
        let rows: Vec<QueueRow> = d1
            .prepare(format!(
                "SELECT id, kind, value FROM {table} ORDER BY id LIMIT {QUEUE_BATCH}"
            ))
            .all()
            .await?
            .results()?;
        if rows.is_empty() {
            break;
        }
        // A purge-everything row arrived after counting: switch to the purge-everything path instead of purging the remaining rows one by one
        if rows.iter().any(|r| r.kind == "everything") {
            let rest: QueueCount = d1
                .prepare(format!(
                    "SELECT count(*) AS n, max(id) AS max_id FROM {table}"
                ))
                .first(None)
                .await?
                .unwrap_or(QueueCount {
                    n: 0,
                    max_id: None,
                    everything: 0,
                });
            let summary = purge_everything_and_clear(&d1, shared_renderer, rest.n).await?;
            return Ok(format!("queue: {done} done, then {summary}"));
        }
        // From the front, take only what fits in one purge (up to 100, body up to the Shared Renderer's limit). Mark only the rows taken as done.
        // Before, the 100 rows read were sent at once, so with many long prefixes the body exceeded the Shared Renderer's limit and it stopped at the same first row every time (2026-11-18)
        // A row naming the same pages as a row before it (the same URL, or another spelling of it) is taken, and deleted with it
        let crate::cache::QueueTake {
            items,
            taken,
            unreadable,
        } = crate::cache::take_from_queue(rows.iter().map(|r| Purge::from_row(&r.kind, &r.value)));
        let bad: Vec<i64> = unreadable.iter().map(|&i| rows[i].id).collect();
        let rows = &rows[..taken];
        if !bad.is_empty() {
            console_warn!("queue: discarding unreadable rows: {bad:?}");
        }
        let outcome = if items.is_empty() {
            PurgeOutcome::Done
        } else {
            purge_via(shared_renderer, &items)
                .await
                .map_err(|e| Error::RustError(format!("{e:?}")))?
        };
        match outcome {
            // Records are deleted only when the purge is accepted (D38)
            PurgeOutcome::Done => {
                let ids: Vec<String> = rows.iter().map(|r| r.id.to_string()).collect();
                d1.prepare(format!(
                    "DELETE FROM {table} WHERE id IN ({})",
                    ids.join(",")
                ))
                .run()
                .await?;
                done += rows.len();
            }
            // An environment without purge (local wrangler dev): nothing was purged, so keep the rows (only unreadable rows are dropped)
            PurgeOutcome::Skipped => {
                if !bad.is_empty() {
                    let ids: Vec<String> = bad.iter().map(|id| id.to_string()).collect();
                    d1.prepare(format!(
                        "DELETE FROM {table} WHERE id IN ({})",
                        ids.join(",")
                    ))
                    .run()
                    .await?;
                }
                return Ok(format!(
                    "queue: {done} done; purge is not available here, {} rows kept",
                    rows.len() - bad.len()
                ));
            }
            other => {
                return Ok(format!(
                    "queue: {done} done, stopped ({other:?}); the rest stays for the next run"
                ))
            }
        }
    }
    Ok(format!("queue: {done} done"))
}

/// Purges the whole Shared Renderer cache and, if accepted, marks rows up to the largest id seen before the purge as done (rows added after that remain).
/// If not accepted (limit, environment without purge, etc.), the rows remain.
async fn purge_everything_and_clear(
    d1: &D1Database,
    shared_renderer: &Fetcher,
    n: u64,
) -> Result<String> {
    let table = crate::PURGE_QUEUE_TABLE;
    let max: QueueCount = d1
        .prepare(format!(
            "SELECT count(*) AS n, max(id) AS max_id FROM {table}"
        ))
        .first(None)
        .await?
        .unwrap_or(QueueCount {
            n: 0,
            max_id: None,
            everything: 0,
        });
    let outcome = purge_via(shared_renderer, &[Purge::Everything])
        .await
        .map_err(|e| Error::RustError(format!("{e:?}")))?;
    if outcome == PurgeOutcome::Done {
        d1.prepare(format!("DELETE FROM {table} WHERE id <= ?"))
            .bind(&[(max.max_id.unwrap_or(0) as f64).into()])?
            .run()
            .await?;
        return Ok(format!("queue: {n} items, purged everything"));
    }
    Ok(format!(
        "queue: {n} items, purge everything was not accepted ({outcome:?}); rows kept"
    ))
}

/// The result of a purge. Being refused by the limit is returned separately from failure (`Reject`).
#[must_use = "the purge may have been rate-limited; decide what to do when it is RateLimited"]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PurgeOutcome {
    /// Purged
    Done,
    /// Refused by the limit (nothing purged). Contains Cloudflare's response
    RateLimited(String),
    /// An environment without purge (local wrangler dev), so nothing was done
    Skipped,
    /// Refused by the limit or failed, so it was queued (`App::purge_queue`). The scheduled job purges it later
    Queued,
}

type CronFn = Box<dyn Fn(context::Cron) -> Boxed<Result<()>>>;

/// The scheduled entry point (plan chapter 13, D31, D38). Called from the site's `#[event(scheduled)]`.
/// Runs the site's jobs (`App::cron`), then removes the login requests that are over (`App::email_login`) and
/// processes the purge queue together.
pub async fn scheduled(
    app: impl std::borrow::Borrow<App>,
    env: Env,
    ctx: ScheduleContext,
) -> Result<()> {
    scheduled_inner(app.borrow(), env, ctx).await
}

async fn scheduled_inner(app: &App, env: Env, ctx: ScheduleContext) -> Result<()> {
    if let Some(job) = &app.core.cron {
        let ctx = context::Cron::new(app.bindings(&env), app.core.purge_queue);
        if let Err(e) = job(ctx).await {
            console_error!("cron: the site job failed: {e}");
        }
    }
    // The first form removes them too, when the next code is asked for. On a site where that is rare, this run is
    // what removes the address of a request that is over from D1: it stays until the next run whose removal
    // succeeds. A failure is logged and stops nothing: the next run, or the next code, removes them.
    // Login sweeps and purge queue draining touch independent tables, so they run concurrently after app.core.cron.
    let purge = app.core.purge_queue.map(|db| {
        let env = &env;
        let ctx = &ctx;
        move || async move {
            let shared_renderer = Fetcher::unchecked_from_js(ctx.exports().get("SharedRenderer")?);
            drain_queue(env, db, &shared_renderer).await
        }
    });
    let report = run_scheduled_maintenance(
        &app.core.login_dbs,
        |db| {
            let env = &env;
            async move {
                if let Err(e) = sweep_logins(env, db).await {
                    console_error!("scheduled: the login requests that are over could not be removed from {}: {e}", db.name());
                }
            }
        },
        purge,
    )
    .await?;
    if let Some(report) = report {
        console_log!("{report}");
    }
    Ok(())
}

/// Runs login DB sweeps concurrently with the optional purge queue drain, waiting for all sweeps to complete even if
/// draining fails.
async fn run_scheduled_maintenance<S, SFut, P, PFut, E>(
    login_dbs: &[crate::D1],
    mut sweep: S,
    purge: Option<P>,
) -> std::result::Result<Option<String>, E>
where
    S: FnMut(crate::D1) -> SFut,
    SFut: Future<Output = ()>,
    P: FnOnce() -> PFut,
    PFut: Future<Output = std::result::Result<String, E>>,
{
    let sweeps = futures_util::future::join_all(login_dbs.iter().copied().map(&mut sweep));
    let drain = async {
        match purge {
            Some(run_purge) => run_purge().await.map(Some),
            None => Ok(None),
        }
    };
    let (_, purge_result) = futures_util::future::join(sweeps, drain).await;
    purge_result
}

/// Removes the login requests that are over, and what answers them, from one database.
async fn sweep_logins(env: &Env, db: crate::D1) -> Result<()> {
    let now = JsValue::from(now_secs() as f64);
    let db = env.d1(db.name())?;
    db.batch(vec![
        db.prepare(crate::LOGIN_SWEEP_ANSWERS_SQL)
            .bind(&[now.clone()])?,
        db.prepare(crate::LOGIN_SWEEP_SQL).bind(&[now])?,
    ])
    .await?;
    Ok(())
}

/// A handler's answer that a message is not done and is to come again.
///
/// - From a queue's consumer (`App::consumer`): Cloudflare delivers it again, up to the queue's `max_retries`, and then
///   moves it to the dead letter queue when the consumer has one (without one, the message is dropped).
/// - From the handler of incoming email (`App::incoming_email`): Cloudflare answers the sender's server with a temporary
///   failure, and that server decides whether and when it sends the message again.
///
/// `?` makes one from an error of a binding (`worker::Error`) and from a `Reject`; `Retry::because(…)` makes one with
/// the site's own reason. The reason goes to the log only.
#[derive(Debug)]
pub struct Retry(String);

impl Retry {
    pub fn because(why: impl std::fmt::Display) -> Self {
        Retry(why.to_string())
    }
}

impl From<Error> for Retry {
    fn from(e: Error) -> Self {
        Retry(e.to_string())
    }
}

/// The error of `forward` and `reply` on an incoming email, which workers-rs gives as JavaScript's own.
impl From<worker::js_sys::Error> for Retry {
    fn from(e: worker::js_sys::Error) -> Self {
        Error::from(e).into()
    }
}

impl From<Reject> for Retry {
    fn from(reject: Reject) -> Self {
        Retry(format!("{reject:?}"))
    }
}

/// A consumer as the manifest holds it: reads the message (JSON text) as the handler's type and calls the handler.
type ConsumerFn =
    std::rc::Rc<dyn Fn(context::Queue, &str) -> Boxed<std::result::Result<(), Retry>>>;

struct Registered {
    /// The site's name for the consumer, and the queue's name at Cloudflare (`crate::Consumer` without its type)
    name: &'static str,
    queue: &'static str,
    /// The handler: its type as a function pointer, and its address. A handler is a function and holds no state of
    /// an `App` (`App::consumer` takes nothing else), so the same one registered by another `App` is the same handler
    handler: (std::any::TypeId, usize),
    /// Maximum number of messages in one batch dispatched concurrently (1 by default: sequential, in order).
    concurrency: usize,
    call: ConsumerFn,
}

/// Every consumer the `App`s of this Worker registered, and which of them each `App` holds.
struct Consumers {
    /// One entry per consumer and handler, whichever `App` registered it first
    entries: Vec<Registered>,
    /// The consumers of an `App`, as indexes into `entries`. `App::consumers` names one of these sets (its index
    /// plus one). An `App` built again with the same consumers gets the set it had: a site builds its manifest on
    /// every request, and neither list grows with the requests
    sets: Vec<Vec<usize>>,
}

thread_local! {
    /// The consumers are kept here, and an `App` holds the number of its own set (`App::consumers`), which is all
    /// `hermet::queue` looks into: an `App` that registered no consumer has none, whatever other `App`s of the
    /// Worker registered. They are not a list inside the `App` because such a field is built and dropped in every
    /// Worker, and a site without queues would carry that code (140 bytes of Wasm when measured, 2026-12-09).
    static CONSUMERS: std::cell::RefCell<Consumers> = const { std::cell::RefCell::new(Consumers { entries: Vec::new(), sets: Vec::new() }) };
}

/// The batch the site's `#[event(queue)]` receives and hands to `hermet::queue`.
pub type QueueBatch = MessageBatch<JsValue>;

/// Default within-batch concurrency for queue consumers: messages in a batch are handled one after another, in order.
const DEFAULT_QUEUE_BATCH_CONCURRENCY: usize = 1;

async fn dispatch_queue_batch<I, T, F, Fut>(messages: I, concurrency: usize, handle: F)
where
    I: IntoIterator<Item = T>,
    F: FnMut(T) -> Fut,
    Fut: Future<Output = ()>,
{
    stream::iter(messages)
        .for_each_concurrent(concurrency.max(1), handle)
        .await;
}

/// The queue entry point. Called from the site's `#[event(queue)]`, with the batch Cloudflare delivers.
///
/// Calls the consumer registered for the batch's queue (`App::consumer` or `App::consumer_concurrent`) once per
/// message and answers Cloudflare for each message separately: a message whose handler returned `Ok(())` is
/// acknowledged, one whose handler returned `Err` is retried, and the other messages of the batch are not affected by
/// it. A message that cannot be read as the handler's type is retried too (it ends in the dead letter queue), and so
/// is every message of a queue the manifest has no consumer for. Each retry is logged with the message's id and the
/// reason.
///
/// By default (`App::consumer`), the messages of a batch are handled one after another, in order. A consumer
/// registered with `App::consumer_concurrent` handles up to its configured number of messages from the same batch
/// concurrently; in that mode messages may finish out of order and must be independent of one another.
///
/// Cloudflare delivers a message at least once: the same message can arrive again after it was handled, so a
/// consumer must be safe to run twice for one message.
pub async fn queue(
    app: impl std::borrow::Borrow<App>,
    batch: QueueBatch,
    env: Env,
    ctx: Context,
) -> Result<()> {
    queue_inner(app.borrow(), batch, env, ctx).await
}

async fn queue_inner(app: &App, batch: QueueBatch, env: Env, ctx: Context) -> Result<()> {
    let name = batch.queue();
    // Only the consumers of the `App` given here: another `App` of this Worker may have registered others
    let Some((consumer, _, concurrency, handle)) = app.consumer_of(&name) else {
        console_error!("queue {name}: the manifest has no App::consumer for this queue; every message of the batch is retried");
        batch.retry_all();
        return Ok(());
    };
    let shared_renderer = Fetcher::unchecked_from_js(ctx.exports().get("SharedRenderer")?);
    let env = &env;
    let shared_renderer = &shared_renderer;
    let name = &name;
    let handle = &handle;
    dispatch_queue_batch(batch.raw_iter(), concurrency, |message| async move {
        let ctx = context::Queue::new(Deps {
            bindings: app.bindings(env),
            cookie_header: None,
            shared_renderer: shared_renderer.clone(),
            sessions: app.session_ctl(env, None, None),
            queue: app.core.purge_queue,
            ip: None,
            access: None,
        });
        let done = match js_sys::JSON::stringify(&message.body())
            .ok()
            .and_then(|text| text.as_string())
        {
            Some(text) => handle(ctx, &text).await,
            None => Err(Retry("the message is not JSON".into())),
        };
        match done {
            Ok(()) => message.ack(),
            Err(Retry(why)) => {
                console_error!(
                    "queue {name}, consumer {}: message {} (delivery {}) is retried: {why}",
                    consumer,
                    message.id(),
                    message.attempts()
                );
                message.retry();
            }
        }
    })
    .await;
    Ok(())
}

/// The handler of incoming email as the manifest holds it (`App::incoming_email`).
type IncomingEmailFn = dyn Fn(
    context::IncomingEmail,
    worker::ForwardableEmailMessage,
) -> Boxed<std::result::Result<(), Retry>>;

/// A handler of incoming email with what names it: its type as a function pointer, and its address, as [`Registered`]
/// has them.
type KnownIncomingEmail = ((std::any::TypeId, usize), &'static IncomingEmailFn);

thread_local! {
    /// Each handler of incoming email an `App` of this Worker was given, once. An `App` holds a reference to one of
    /// them, which needs no code to be dropped: a site that receives no email carries nothing of this. A manifest that
    /// is built on every request finds the handler it had, so the list does not grow with the requests.
    static INCOMING_EMAIL: std::cell::RefCell<Vec<KnownIncomingEmail>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The entry point of incoming email. Called from the site's `#[event(email)]`, with the message Cloudflare delivers.
///
/// Calls the handler of the manifest (`App::incoming_email`) once. When it returns `Ok(())`, the message is accepted.
/// When it returns `Err`, this returns an error, and Cloudflare answers the sender's server with a temporary failure:
/// that server may send the message again. The reason goes to the log only. A manifest without a handler is such a
/// failure too.
///
/// The same message can arrive more than once, also after it was accepted: a handler must be safe to run again.
pub async fn incoming_email(
    app: impl std::borrow::Borrow<App>,
    message: worker::ForwardableEmailMessage,
    env: Env,
    ctx: Context,
) -> Result<()> {
    incoming_email_inner(app.borrow(), message, env, ctx).await
}

async fn incoming_email_inner(
    app: &App,
    message: worker::ForwardableEmailMessage,
    env: Env,
    ctx: Context,
) -> Result<()> {
    let done = match app.core.incoming_email {
        Some(handle) => {
            let shared_renderer = Fetcher::unchecked_from_js(ctx.exports().get("SharedRenderer")?);
            let deps = Deps {
                bindings: app.bindings(&env),
                cookie_header: None,
                shared_renderer,
                sessions: app.session_ctl(&env, None, None),
                queue: app.core.purge_queue,
                ip: None,
                access: None,
            };
            handle(context::IncomingEmail::new(deps), message).await
        }
        None => Err(Retry("the manifest has no App::incoming_email".into())),
    };
    done.map_err(|Retry(why)| {
        // Neither the addresses nor the subject: they are the sender's and the recipient's
        console_error!(
            "incoming email: a message was not accepted, and its sender may send it again: {why}"
        );
        // What is thrown says nothing of the reason, whatever becomes of its text outside the Worker
        Error::RustError(
            "the message was not accepted for now (the reason is in the Worker's log)".into(),
        )
    })
}

/// Why a form or API refuses a request. Maps to a status code.
///
/// Values may be added later, so a `match` on it in a site needs a `_ =>` arm (`#[non_exhaustive]`). With that arm, the
/// site keeps compiling when a value is added.
#[derive(Debug)]
#[non_exhaustive]
pub enum Reject {
    /// 400: the input is broken or incomplete
    BadRequest,
    /// 401: login required
    Login,
    /// 403: logged in, but this member type may not do it. For a handler that decides this itself. (`.only_for(…)` on a
    /// form or an API answers the same status from the Gate, without calling the handler.)
    Forbidden,
    /// 404: no such entry point (refuses an entry point that cannot be used for lack of configuration, without revealing it exists)
    NotFound,
    /// 429: rate limit (the session store refused writes in a short period, etc.)
    TooManyRequests,
    /// 429 with `Retry-After`: the limit is the site's own (a count it keeps), and it knows in how many seconds a new
    /// request can pass
    RetryAfter(u32),
    /// 500: error during processing. Details go only to the log
    Internal(Error),
    /// 503: something the handler needs did not answer, and going on without it would be wrong (an exact limit whose
    /// count in D1 cannot be taken)
    Unavailable,
    /// 422, from a form: the input was not accepted and nothing was saved, and this page is shown in answer, with the
    /// input and the reasons in it ([`InvalidPage`]). From an API (which answers data, not a page) it is a bare 422.
    Invalid(InvalidPage),
}

/// The page a form shows again when its input is not accepted: `Err(Reject::Invalid(InvalidPage::of(&view)))` from the
/// form's handler, answered with 422 and `Cache-Control: private, no-store`.
///
/// A form that saved something answers 303, so that a reload does not send it twice. A form that saved nothing has no such
/// reason: it may show the page again, with what was typed and why it was refused. The Gate renders the page here, for this
/// one response: it is not a page of the manifest, the Shared Renderer and its cache are not involved, and the HTML holds what
/// this visitor sent. The view is an ordinary template, so the input is escaped as any other value.
///
/// The form is in the HTML as rendered: it is there without JS. The Server Islands of the document (a header that shows who
/// is logged in) run as on a page and arrive as on a page.
///
/// The Islands get no path values (`RouteParams` is empty): a form's path has none. Show the form's own page, or one
/// whose Islands do not read a `{param}`. A page of another path whose Islands read its values (a product page, from a
/// form at `/cart/add`) is not what this is for: its Islands would find nothing.
pub struct InvalidPage {
    html: String,
    islands: Vec<Island>,
    /// The language the document was written in, which its Islands are run in: the form's, in a handler that takes it
    /// (`context::Form<Lang>`); none elsewhere, and nothing on a site without languages
    #[cfg(feature = "locales")]
    language: crate::locale::IslandLang,
    /// An Island that takes another language type than the form's, which stops the answer before any Island runs
    /// ([`InvalidPage::written_in`])
    #[cfg(feature = "locales")]
    other_language: Option<String>,
}

impl std::fmt::Debug for InvalidPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "InvalidPage({} bytes)", self.html.len())
    }
}

impl InvalidPage {
    /// A view that is a whole document (`<head>` and `<body>`). Its Server Islands (`islands { … }`) are wired.
    pub fn of<U: Template + DocumentTemplate>(document: &U) -> Self {
        let mut registry = IslandRegistry::<OnInvalidPage>::with(Vec::new());
        U::wire(&mut registry);
        InvalidPage {
            html: Markup::wired(document).into_html(),
            islands: registry.islands,
            #[cfg(feature = "locales")]
            language: crate::locale::rendering_lang(),
            #[cfg(feature = "locales")]
            other_language: None,
        }
    }

    /// A view put in the site's layout, as `PageBody::layout` does for a page: `layout` receives the view as a
    /// [`PageMain`] and returns the whole document. The Server Islands of both are wired.
    pub fn in_layout<V, U, M>(view: V, layout: M) -> Self
    where
        V: Template,
        U: Template + DocumentTemplate,
        M: FnOnce(PageMain<V>) -> U,
    {
        const {
            assert!(
                crate::shared_placeholder_name(V::PLACEHOLDER_NAMES, U::PLACEHOLDER_NAMES).is_none(),
                "the view and its layout have a Server Island placeholder (data-island) with the same name: one name is one placeholder and one Island"
            )
        };
        let mut registry = IslandRegistry::<OnInvalidPage>::with(Vec::new());
        V::wire(&mut registry);
        U::wire(&mut registry);
        InvalidPage {
            html: Markup::wired(&layout(PageMain(view))).into_html(),
            islands: registry.islands,
            #[cfg(feature = "locales")]
            language: crate::locale::rendering_lang(),
            #[cfg(feature = "locales")]
            other_language: None,
        }
    }

    /// [`InvalidPage::of`] in a form's language (`context::Form::invalid_page`): its Islands may take the language.
    #[cfg(feature = "locales")]
    pub(crate) fn of_in<L: Locale, U: Template + DocumentTemplate>(
        locale: L,
        document: &U,
    ) -> Self {
        Self::written_in(locale, |registry| {
            U::wire(registry);
            Markup::wired(document)
        })
    }

    /// [`InvalidPage::in_layout`] in a form's language (`context::Form::invalid_page_in_layout`).
    #[cfg(feature = "locales")]
    pub(crate) fn in_layout_in<L, V, U, M>(locale: L, view: V, layout: M) -> Self
    where
        L: Locale,
        V: Template,
        U: Template + DocumentTemplate,
        M: FnOnce(PageMain<V>) -> U,
    {
        const {
            assert!(
                crate::shared_placeholder_name(V::PLACEHOLDER_NAMES, U::PLACEHOLDER_NAMES).is_none(),
                "the view and its layout have a Server Island placeholder (data-island) with the same name: one name is one placeholder and one Island"
            )
        };
        Self::written_in(locale, |registry| {
            V::wire(registry);
            U::wire(registry);
            Markup::wired(&layout(PageMain(view)))
        })
    }

    /// The document `write` renders, written in `locale`, and the Islands it wires, which run in it. An Island of another
    /// language type than `L` is kept as the reason the Gate answers 500 before any Island runs: the compiler does not
    /// compare them, since the template is written apart from the site's type, and its index of languages would name
    /// another language in its own type.
    #[cfg(feature = "locales")]
    fn written_in<L: Locale>(
        locale: L,
        write: impl FnOnce(&mut IslandRegistry<OnPage>) -> Markup,
    ) -> Self {
        let language = crate::locale::locale_index(locale);
        let mut registry = IslandRegistry::<OnPage>::with(Vec::new());
        let html = crate::locale::render_in(Some(language), || write(&mut registry).into_html());
        let other_language = other_language(
            &registry.islands,
            std::any::TypeId::of::<L>(),
            std::any::type_name::<L>(),
        );
        InvalidPage {
            html,
            islands: registry.islands,
            language: Some(language),
            other_language,
        }
    }
}

/// Why the Islands of a page a form shows cannot run in the form's language (`site`, the site's language type): the
/// first Island that takes another language type. Not generic, so that one copy is in the Worker.
#[cfg(feature = "locales")]
#[inline(never)]
fn other_language(
    islands: &[Island],
    site: std::any::TypeId,
    site_name: &'static str,
) -> Option<String> {
    islands.iter().find_map(|island| match island.locale {
        Some((of, name)) if of != site => Some(format!(
            "the Server Island \"{}\" takes the language type {name}, and the form's is {site_name}: an Island takes context::ServerIsland<{site_name}>, or context::ServerIsland without a language",
            island.name
        )),
        _ => None,
    })
}

impl From<Error> for Reject {
    fn from(e: Error) -> Self {
        Reject::Internal(e)
    }
}

// `params.require("name")?` in a `load` or a Server Island (hermet::Result) and in a handler that returns Reject
// (at `logged_in(…)`): the same error, handled the way each of them handles any other
impl From<crate::MissingRouteParam> for Error {
    fn from(e: crate::MissingRouteParam) -> Self {
        Error::RustError(e.to_string())
    }
}

// `Lang::path("/articles/1")?` in a `load`, an Island or a handler: the same as a missing route parameter
impl From<crate::PagePathRefused> for Error {
    fn from(e: crate::PagePathRefused) -> Self {
        Error::RustError(e.to_string())
    }
}

impl From<crate::PagePathRefused> for Reject {
    fn from(e: crate::PagePathRefused) -> Self {
        Reject::Internal(e.into())
    }
}

impl From<crate::MissingRouteParam> for Reject {
    fn from(e: crate::MissingRouteParam) -> Self {
        Reject::Internal(e.into())
    }
}

impl Reject {
    fn status(&self) -> u16 {
        match self {
            Reject::BadRequest => 400,
            Reject::Login => 401,
            Reject::Forbidden => 403,
            Reject::NotFound => 404,
            Reject::TooManyRequests | Reject::RetryAfter(_) => 429,
            Reject::Internal(_) => 500,
            Reject::Unavailable => 503,
            Reject::Invalid(_) => 422,
        }
    }
}

/// Where to go after processing a form (the R of PRG; plan 8.4). Normally a same-site path (`Redirect::to`).
/// Only a separately named entry point (`Redirect::external`) sends to an external site.
pub struct Redirect {
    to: String,
    cookies: Vec<Cookie>,
}

impl Redirect {
    /// To a same-site path. A user-specified return destination (`next` etc.) is accepted with `LocalUrl::new` and passed here.
    pub fn to(to: crate::LocalUrl) -> Self {
        Redirect {
            to: to.as_str().to_string(),
            cookies: Vec::new(),
        }
    }

    /// To an external site (payment page, external identity provider, etc.). Pass a destination the site decided, explicitly.
    /// Do not use a value the user sent as the destination as is (that would be an open redirect).
    pub fn external(to: crate::ExternalUrl) -> Self {
        Redirect {
            to: to.as_str().to_string(),
            cookies: Vec::new(),
        }
    }

    pub fn set_cookie(mut self, cookie: Cookie) -> Self {
        self.cookies.push(cookie);
        self
    }
}

/// An API response. Returns the value as JSON.
pub struct Json<T> {
    value: T,
    cookies: Vec<Cookie>,
}

impl<T: serde::Serialize> Json<T> {
    pub fn new(value: T) -> Self {
        Json {
            value,
            cookies: Vec::new(),
        }
    }

    pub fn set_cookie(mut self, cookie: Cookie) -> Self {
        self.cookies.push(cookie);
        self
    }
}

/// An API body.
pub struct ApiBody(String);

impl ApiBody {
    pub(crate) fn of(body: String) -> Self {
        ApiBody(body)
    }

    /// Parses it as JSON. 400 if it cannot be parsed.
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> std::result::Result<T, Reject> {
        serde_json::from_str(&self.0).map_err(|_| Reject::BadRequest)
    }
}

/// What an Access application's check gives: the person, or the answer to send in place of the page or the handler.
type Admission = std::result::Result<std::rc::Rc<crate::AccessIdentity>, Result<Response>>;

/// The check of `cloudflare_access(…)` for one application. All of it is behind the function, which is made where a site
/// writes `cloudflare_access`: a site that does not write it has no token, key or signature code in its Worker.
struct AccessGuard {
    app: crate::AccessApp,
    /// Adds the application to the ones the manifest names ([`AppCore::access_apps`]). Reached through the guard, so that
    /// it is in the Worker of a site with a guard alone
    name: fn(crate::AccessApp, &mut String),
    check: fn(
        crate::AccessApp,
        Option<String>,
        String,
        &Context,
    ) -> futures_util::future::LocalBoxFuture<'_, Admission>,
}

impl AccessGuard {
    fn new(app: crate::AccessApp) -> Self {
        fn check(
            app: crate::AccessApp,
            token: Option<String>,
            path: String,
            ctx: &Context,
        ) -> futures_util::future::LocalBoxFuture<'_, Admission> {
            Box::pin(async move {
                crate::identity::identify(app, token.as_deref(), now_secs(), ctx)
                    .await
                    .map(std::rc::Rc::new)
                    .map_err(|why| {
                        // The reason goes to the log alone, without anything of the token
                        console_warn!("{path}: no one from Cloudflare Access ({why:?})");
                        if why == crate::identity::NoIdentity::Keys {
                            plain(503, "Service Unavailable")
                        } else {
                            plain(403, "Forbidden")
                        }
                    })
            })
        }
        let name = |app: crate::AccessApp, named: &mut String| {
            let comma = if named.is_empty() { "" } else { ", " };
            *named += &format!("{comma}{}/{}", app.team, app.aud);
        };
        AccessGuard { app, name, check }
    }

    async fn admit(&self, headers: &Headers, path: &str, ctx: &Context) -> Admission {
        let token = headers.get("cf-access-jwt-assertion").ok().flatten();
        (self.check)(self.app, token, path.to_string(), ctx).await
    }
}

type WriteFn =
    Box<dyn Fn(Deps, Option<Session>, String) -> Boxed<std::result::Result<Response, Reject>>>;
/// As [`WriteFn`], for a form with a file: it reads the body itself
type UploadFn =
    Box<dyn Fn(Deps, Option<Session>, Request) -> Boxed<std::result::Result<Response, Reject>>>;

/// What a form's body is, with the site's handler. The code of an upload is behind the function, which is made where a
/// site writes `Form::upload`: a site that does not write it has none of it in its Worker.
enum FormHandle {
    Fields(WriteFn),
    Upload(UploadFn),
}

/// A form endpoint (POST): `Form::at`, or `Form::upload` for a form with a file. Redirects back with 303 after processing.
///
/// `Lc` is the language type its handler reads: [`NoLocale`] for one that takes `context::Form`, and the site's for one
/// that takes `context::Form<Lang>`. `App::form` checks it against the site's. A site writes `Form` without it.
pub struct Form<Lc = NoLocale> {
    route: FormRoute,
    _locale: std::marker::PhantomData<fn() -> Lc>,
}

/// A form as the manifest keeps it, whatever the language type its handler reads: `App::form` moves it out of the
/// [`Form`] in one piece
struct FormRoute {
    pattern: Pattern,
    handle: FormHandle,
    /// Of a form at [`cloudflare_access`]
    access: Option<AccessGuard>,
    only_for: Option<Vec<Member>>,
    limits: Vec<crate::Limit>,
}

/// The language types of the forms a site takes (`App::form`): a form whose handler reads no language ([`NoLocale`]),
/// and, on a site with languages, one whose handler takes `context::Form<Site>`.
///
/// The site is `Self`, and not the form: the compiler knows the site's type, and so finds the one language type a form of
/// a site without languages can have. A closure then names no type.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a form of language type `{Lc}` cannot be added to an `App<{Self}>`",
    label = "the form's language type is not the site's",
    note = "a form whose handler takes `context::Form<Lang>` is added to the `App<Lang>` that `.locales()` made, with the same `Lang`"
)]
pub trait TakesForm<Lc> {}
impl TakesForm<NoLocale> for NoLocale {}
#[cfg(feature = "locales")]
impl<L: Locale> TakesForm<L> for L {}
#[cfg(feature = "locales")]
impl<L: Locale> TakesForm<NoLocale> for L {}

/// A site with languages, for [`Routes::form`]: a form sent without `{hermet:lang-field}` is a 400 there, and a site
/// without languages cannot write the field. Such a site writes the path alone; registered after `.locales::<Lang>()`, a
/// closure at a path alone does not compile until it says whether it reads the language.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`routes.form(…)` is for a site with languages",
    label = "the site these routes are from has no languages",
    note = "on a site without languages, write the path alone: `Form::at(\"/contact\", |ctx, form| async move {{ … }})`",
    note = "on a site with languages, take `routes` from the site after `.locales::<Lang>()`"
)]
pub trait WithLanguages {}
#[cfg(feature = "locales")]
impl<L: Locale> WithLanguages for L {}

/// What `Form::at` takes first: the path (`"/contact"`), or, on a site with languages, the path from [`Routes::form`],
/// whose handler reads the language. Either can be in [`cloudflare_access`]`(STAFF, …)`. `Lc` is inferred.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a path `Form::at` takes",
    label = "not a path",
    note = "write the path (`\"/contact\"`, or `&path` for a `String`); on a site with languages, `routes.form(\"/contact\")` with `let routes = site.routes();` for a closure that reads the language; for the people Cloudflare Access lets in, `cloudflare_access(STAFF, …)` around either"
)]
pub trait FormRoutePath<Lc: SiteLocale> {
    /// What the handler receives: `context::Form`, or `context::AccessForm` at `cloudflare_access(…)`
    #[doc(hidden)]
    type Context: 'static;
    #[doc(hidden)]
    fn form_path(&self) -> &str;
    #[doc(hidden)]
    fn guard(&self) -> FormGuard {
        FormGuard(None)
    }
    /// `None` when Cloudflare Access let no one in, whom the Gate has answered before the body was read ([`write`])
    #[doc(hidden)]
    fn context(deps: Deps, session: Option<Session>, locale: Lc::Current) -> Option<Self::Context>;
}
/// The guard of a form's path, if it has one.
#[doc(hidden)]
pub struct FormGuard(Option<AccessGuard>);

impl<Lc: SiteLocale, T: AsRef<str> + ?Sized> FormRoutePath<Lc> for &T {
    type Context = context::Form<Lc>;
    fn form_path(&self) -> &str {
        self.as_ref()
    }
    fn context(deps: Deps, session: Option<Session>, locale: Lc::Current) -> Option<Self::Context> {
        Some(context::Form::new(deps, session, locale))
    }
}
/// `P` is a path of its own, not another `cloudflare_access(…)`: a form has one application.
impl<Lc: SiteLocale, P: FormRoutePath<Lc, Context = context::Form<Lc>>> FormRoutePath<Lc>
    for AccessRoute<P>
{
    type Context = context::AccessForm<Lc>;
    fn form_path(&self) -> &str {
        self.path.form_path()
    }
    fn guard(&self) -> FormGuard {
        FormGuard(Some(AccessGuard::new(self.app)))
    }
    fn context(mut deps: Deps, _: Option<Session>, locale: Lc::Current) -> Option<Self::Context> {
        let identity = deps.access.take()?;
        Some(context::AccessForm::new(deps, identity, locale))
    }
}

/// The path of a form whose handler reads the language, with the site's language type ([`Routes::form`]).
#[must_use]
pub struct FormPath<'a, L> {
    path: &'a str,
    _locale: std::marker::PhantomData<fn() -> L>,
}
impl<L: SiteLocale> FormRoutePath<L> for FormPath<'_, L> {
    type Context = context::Form<L>;
    fn form_path(&self) -> &str {
        self.path
    }
    fn context(deps: Deps, session: Option<Session>, locale: L::Current) -> Option<Self::Context> {
        Some(context::Form::new(deps, session, locale))
    }
}

impl<Lc: FormLocale> Form<Lc> {
    /// A form: `Form::at("/contact", contact::receive)`, with
    /// `async fn receive(ctx: context::Form, form: FormData) -> Result<Redirect, Reject>`. The handler receives what it may
    /// do ([`crate::context::Form`]) and, apart from it, what was sent ([`FormData`]).
    ///
    /// On a site with languages, a handler that takes `context::Form<Lang>` has the language of the page the form was
    /// sent from (`ctx.locale()`), which the form sends in the field `{hermet:lang-field}` writes. The Gate reads the
    /// field before it calls the handler, and answers 400 without calling it when the field is missing, empty, sent
    /// twice, or not the tag of one of the site's languages as Hermet writes it (`ja`, not `JA`). The handler gets the
    /// form's values without the field, and runs in the language: a view it renders writes it
    /// (`ctx.invalid_page(&view)`). A handler that takes `context::Form` reads no language, and needs no field.
    ///
    /// The language is for what the answer shows. A visitor can send any language of the site, whatever page they were
    /// on: it does not decide who may do what (sessions and `only_for` do), nor a price or another decision of the site.
    ///
    /// A closure on a site without languages needs no types:
    ///
    /// ```
    /// use hermet::{App, Form, LocalUrl, Redirect, Reject};
    /// fn add(app: App) -> App {
    ///     app.form(Form::at("/contact", |ctx, form| async move {
    ///         let _name = form.get("name").ok_or(Reject::BadRequest)?;
    ///         let _guest = ctx.session().is_none();
    ///         Ok(Redirect::to(LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?))
    ///     }))
    /// }
    /// ```
    ///
    /// On a site with languages it says whether it reads the language: with the path from [`Routes::form`] it does, and
    /// `ctx` has `locale()`. One that reads none names its context, `|ctx: context::Form, form|`. A form registered before
    /// `.locales::<Lang>()` reads none either, and needs no type. After it, the path alone and no type does not compile:
    #[cfg_attr(
        feature = "locales",
        doc = r#"
```
# #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
use hermet::{context, App, Form, Reject};
fn add(site: App<Lang>) -> App<Lang> {
    let routes = site.routes();
    site.form(Form::at(routes.form("/contact"), |ctx, _form| async move { let _: Lang = ctx.locale(); Err(Reject::BadRequest) }))
        .form(Form::at("/newsletter", |ctx: context::Form, _form| async move { let _ = ctx.session(); Err(Reject::BadRequest) }))
}
fn add_before(site: App) -> App<Lang> {
    site.form(Form::at("/newsletter", |ctx, _form| async move { let _ = ctx.session(); Err(Reject::BadRequest) })).locales::<Lang>()
}
```

```compile_fail,E0283
# #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
use hermet::{App, Form, Reject};
fn add(site: App<Lang>) -> App<Lang> { site.form(Form::at("/contact", |ctx, _form| async move { let _ = ctx.session(); Err(Reject::BadRequest) })) }
```
"#
    )]
    ///
    /// **At [`cloudflare_access`]`(STAFF, "/staff/price")`** the form is for the people an application of Cloudflare Access
    /// lets in: anyone else gets 403 before the body is read. The handler receives [`context::AccessForm`], whose
    /// `identity()` says who it is, and which has no `session()`. On a site with languages the path inside is written as
    /// above, `cloudflare_access(STAFF, routes.form("/staff/price"))`, and the context is `context::AccessForm<Lang>`.
    ///
    /// ```
    /// use hermet::{cloudflare_access, AccessApp, App, Form, LocalUrl, Redirect, Reject};
    /// const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
    /// fn add(app: App) -> App {
    ///     app.form(Form::at(cloudflare_access(STAFF, "/staff/price"), |ctx, form| async move {
    ///         let _price = form.get("price").ok_or(Reject::BadRequest)?;
    ///         let _changed_by = ctx.identity().subject();
    ///         Ok(Redirect::to(LocalUrl::new("/staff").ok_or(Reject::BadRequest)?))
    ///     }))
    /// }
    /// ```
    ///
    /// ```compile_fail,E0599
    /// use hermet::{cloudflare_access, AccessApp, App, Form, Reject};
    /// const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
    /// fn add(app: App) -> App {
    ///     app.form(Form::at(cloudflare_access(STAFF, "/staff/price"), |ctx, _form| async move { let _ = ctx.session(); Err(Reject::BadRequest) }))
    /// }
    /// ```
    #[cfg_attr(
        feature = "locales",
        doc = r#"
```
# #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
use hermet::{cloudflare_access, AccessApp, App, Form, Reject};
const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
fn add(site: App<Lang>) -> App<Lang> {
    let routes = site.routes();
    site.form(Form::at(cloudflare_access(STAFF, routes.form("/staff/price")), |ctx, _form| async move {
        let (_, _): (Lang, &str) = (ctx.locale(), ctx.identity().email());
        Err(Reject::BadRequest)
    }))
}
```
"#
    )]
    pub fn at<R, F, Fut>(route: R, handle: F) -> Self
    where
        R: FormRoutePath<Lc>,
        F: Fn(R::Context, FormData) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Redirect, Reject>> + 'static,
    {
        // Only the part that calls the handler and boxes the result is duplicated per handler type.
        // The 400 for an unreadable body and building the 303 response live in one place, form_response (keeps the Wasm small. 2026-11-21)
        let handle: WriteFn = Box::new(move |deps, session, body| {
            form_response(Lc::read_form(
                FormData::parse(&body),
                |locale, form| match R::context(deps, session, locale) {
                    Some(ctx) => Box::pin(handle(ctx, form)),
                    None => Box::pin(async { Err(Reject::Forbidden) }),
                },
            ))
        });
        Self::of(&route, FormHandle::Fields(handle))
    }

    /// A form with a file, which goes to R2 as it arrives:
    /// `Form::upload("/photos", Upload::to(PHOTOS, "photo", BodyLimit::mib(10)), photos::add)`, with
    /// `async fn add(ctx: context::Form, form: FormData, file: SentFile) -> Result<Redirect, Reject>`.
    ///
    /// The path and the context are those of [`Form::at`], and `limit` and `only_for` work as there. The form in the
    /// page is an ordinary one, and needs no JS: `<form method="post" action="/photos" enctype="multipart/form-data">`.
    ///
    /// - **The file field is the last field of the form.** Its other fields, `{hermet:lang-field}` too, come before it, and
    ///   a button after it has no `name`. The handler has their values before the file is read, and Hermet knows from the
    ///   order how long the file is. A form with a field after the file gets 400, and nothing is stored,
    ///   also when the handler refuses the form without storing the file. The handler may have run by then. Of a file over
    ///   twice the limit the rest is not read, and the handler's answer is sent
    /// - Who may send it (the Origin, `only_for`, [`cloudflare_access`]) and the declared limits are checked before the body
    ///   is read. The handler is called when the fields were read, and the file is stored when it calls
    ///   [`IncomingFile::store`](crate::IncomingFile::store)
    /// - The handler also gets [`SentFile::Nothing`](crate::SentFile::Nothing) and
    ///   [`SentFile::TooLarge`](crate::SentFile::TooLarge), and can show the page again for them ([`Reject::Invalid`])
    /// - If the handler answers `Err(…)` after the file was stored, Hermet deletes the object. An object can be left without
    ///   its row in a database when the Worker is stopped between the two
    /// - One file per form. An upload is not public: the site decides who gets it, with a [`File`] of an API
    ///
    /// ```
    /// use hermet::{App, BodyLimit, FileKind, Form, LocalUrl, Redirect, Reject, SentFile, Upload, R2};
    /// const PHOTOS: R2 = R2::binding("PHOTOS");
    /// fn add(app: App) -> App {
    ///     app.form(Form::upload("/photos", Upload::to(PHOTOS, "photo", BodyLimit::mib(10)), |ctx, form, file| async move {
    ///         let _caption = form.get("caption").ok_or(Reject::BadRequest)?;
    ///         let _guest = ctx.session().is_none();
    ///         let SentFile::File(file) = file else { return Err(Reject::BadRequest) };
    ///         if !file.first_bytes().starts_with(b"\x89PNG\r\n\x1a\n") {
    ///             return Err(Reject::BadRequest);
    ///         }
    ///         let key = format!("photos/{}", file.random_name()?);
    ///         file.store(&key, FileKind::Png).await?;
    ///         Ok(Redirect::to(LocalUrl::new("/thanks").ok_or(Reject::BadRequest)?))
    ///     }))
    /// }
    /// ```
    ///
    /// A bucket is needed, and a limit:
    ///
    /// ```compile_fail,E0061
    /// let _ = hermet::Upload::to(hermet::R2::binding("PHOTOS"), "photo");
    /// ```
    ///
    /// ```compile_fail,E0277
    /// let _ = hermet::Upload::to(hermet::Kv::binding("PHOTOS"), "photo", hermet::BodyLimit::mib(1));
    /// ```
    #[cfg_attr(
        feature = "locales",
        doc = r#"
```
# #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
use hermet::{App, BodyLimit, Form, Reject, Upload, R2};
fn add(site: App<Lang>) -> App<Lang> {
    let routes = site.routes();
    let to = Upload::to(R2::binding("PHOTOS"), "photo", BodyLimit::mib(10));
    site.form(Form::upload(routes.form("/photos"), to, |ctx, _form, _file| async move { let _: Lang = ctx.locale(); Err(Reject::BadRequest) }))
}
```
"#
    )]
    pub fn upload<R, F, Fut>(route: R, upload: crate::Upload, handle: F) -> Self
    where
        R: FormRoutePath<Lc>,
        F: Fn(R::Context, FormData, crate::SentFile) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Redirect, Reject>> + 'static,
    {
        let handle = std::rc::Rc::new(handle);
        let handle: UploadFn = Box::new(move |deps, session, req| {
            let handle = handle.clone();
            Box::pin(async move {
                let bucket = deps.bindings().env.bucket(upload.bucket.name())?;
                let call: crate::upload::Call = Box::new(move |form, file| {
                    form_response(Lc::read_form(Some(form), |locale, form| {
                        match R::context(deps, session, locale) {
                            Some(ctx) => Box::pin(handle(ctx, form, file)),
                            None => Box::pin(async { Err(Reject::Forbidden) }),
                        }
                    }))
                });
                crate::upload::run(upload, req, bucket, call).await
            })
        });
        Self::of(&route, FormHandle::Upload(handle))
    }

    fn of<R: FormRoutePath<Lc>>(route: &R, handle: FormHandle) -> Self {
        Form {
            route: FormRoute {
                pattern: fixed_write_path(route.form_path()),
                handle,
                access: route.guard().0,
                only_for: None,
                limits: Vec::new(),
            },
            _locale: std::marker::PhantomData,
        }
    }
}

/// How a form's handler reads the language: not at all ([`NoLocale`]), or from the field of the form.
#[doc(hidden)]
pub trait FormLocale: SiteLocale + Sized {
    /// Makes the handler's work for a form's values. `None`, a 400, for a body that could not be read (`None`) or is not such a form.
    #[doc(hidden)]
    fn read_form<T: 'static>(
        form: Option<FormData>,
        call: impl FnOnce(Self::Current, FormData) -> Boxed<T>,
    ) -> Option<Boxed<T>>;
}

impl FormLocale for NoLocale {
    fn read_form<T: 'static>(
        form: Option<FormData>,
        call: impl FnOnce((), FormData) -> Boxed<T>,
    ) -> Option<Boxed<T>> {
        form.map(|form| call((), form))
    }
}

#[cfg(feature = "locales")]
impl<L: Locale> FormLocale for L {
    fn read_form<T: 'static>(
        form: Option<FormData>,
        call: impl FnOnce(L, FormData) -> Boxed<T>,
    ) -> Option<Boxed<T>> {
        in_form_language(form, call)
    }
}

/// The language of a form's body and its values without the field (a handler that takes `context::Form<Lang>`): `None`,
/// a 400, for a body that cannot be read, and for a field that is missing, empty, sent twice, or not one of the site's
/// tags as Hermet writes them (`ja`, not `JA`): anything else is not a form a page of the site sent.
#[cfg(feature = "locales")]
fn form_language<L: Locale>(form: Option<FormData>) -> Option<(L, FormData)> {
    let mut form = form?;
    let tag = form.take_lang_field()?;
    let locale = *L::ALL.iter().find(|l| l.tag() == tag)?;
    Some((locale, form))
}

/// The handler's work for a form's body, in the form's language: the call that makes it, and each poll of it. A closure
/// may render a view before it returns its future, and that view is in the language too. `None`, a 400, as
/// [`form_language`].
#[cfg(feature = "locales")]
fn in_form_language<L: Locale, T: 'static>(
    form: Option<FormData>,
    call: impl FnOnce(L, FormData) -> Boxed<T>,
) -> Option<Boxed<T>> {
    let (locale, form) = form_language::<L>(form)?;
    Some(crate::locale::made_in_language(
        Some(crate::locale::locale_index(locale)),
        || call(locale, form),
    ))
}

impl<Lc> Form<Lc> {
    /// A limit at the form's entrance: `Limit::brake(BRAKE).per_client()` or `.per_route()`. The Gate applies it after
    /// the Origin check, `only_for` and the checks of the body's size and type from the headers, before the body is read.
    /// A request over the limit gets 429 and the handler is not called. Several limits are applied in the order written.
    /// A limit that names a binding the Worker does not have answers 500, with the reason in the log.
    ///
    /// A brake slows a flood down and does not hold a number (see [`crate::Limit::brake`]). For a key that is known only
    /// once the body is read (the account typed into a login form), the handler calls [`Deps::limit`].
    pub fn limit(mut self, limit: crate::Limit) -> Self {
        self.route.limits.push(limit);
        self
    }

    /// Only these member types can send it (the same list as a page's `only_for`). The Gate decides before the body is read
    /// and the handler is called. Another member type gets 403. A guest is sent to the login page with a 303 (`App::guest_redirect`;
    /// `next` is the page the form was sent from), or gets 401 on a site without one: what was typed is not kept either way.
    /// Without `only_for`, the handler is called for everyone, guests included, and decides itself. A form at
    /// [`cloudflare_access`] with `.only_for(…)` as well needs both: Access is asked first.
    pub fn only_for(mut self, members: impl IntoIterator<Item = Member>) -> Self {
        self.route.only_for = Some(members.into_iter().collect());
        self
    }
}

/// Sets `Location` to `to`: a path of the site gets the site's base path, and an external URL stays as it is.
fn set_location(headers: &Headers, to: &str) -> Result<()> {
    headers.set("location", &public_url(crate::__base_path(), to))
}

/// The URL of a request as the site's code and routing know it: without the base path. `Err` is the answer to a request
/// outside it: `/blog` alone goes to `/blog/`, and everything else is 404 (the route of the Worker is `/blog/*`, so neither
/// comes from Cloudflare; a Worker reached at an address of its own can get them).
fn site_url(mut url: worker::Url) -> Result<std::result::Result<worker::Url, Response>> {
    let base = crate::__base_path();
    if base.is_empty() {
        return Ok(Ok(url));
    }
    if let Some(path) = site_path(base, url.path()) {
        let path = path.to_string();
        url.set_path(&path);
        return Ok(Ok(url));
    }
    if url.path() != base {
        return plain(404, "Not Found").map(Err);
    }
    url.set_path(&format!("{base}/"));
    let headers = write_headers()?;
    headers.set("location", url.as_str())?;
    Ok(Err(Response::empty()?
        .with_status(308)
        .with_headers(headers)))
}

/// Turns a form handler's result into a 303 response (shared by every `Form::at`). 400 if the body could not be read (`None`).
fn form_response(
    fut: Option<Boxed<std::result::Result<Redirect, Reject>>>,
) -> Boxed<std::result::Result<Response, Reject>> {
    Box::pin(async move {
        let redirect = fut.ok_or(Reject::BadRequest)?.await?;
        let headers = write_headers()?;
        set_location(&headers, &redirect.to)?;
        for c in &redirect.cookies {
            headers.append("set-cookie", &c.header_value())?;
        }
        Ok(Response::empty()?.with_status(303).with_headers(headers))
    })
}

/// Who an address is, from the site's function of a login flow ([`EmailLogin::member`]): the user, the member type
/// and the small values of the session that starts.
pub struct LoggedIn {
    user: crate::User,
    member: Member,
    values: Vec<(String, String)>,
}

impl LoggedIn {
    pub fn new(user: crate::User, member: Member) -> Self {
        LoggedIn {
            user,
            member,
            values: Vec::new(),
        }
    }

    /// A value of the session (`Session::value`), as the third argument of `sessions().start` gives.
    pub fn value(mut self, key: &str, value: &str) -> Self {
        self.values.push((key.to_string(), value.to_string()));
        self
    }
}

// The site's functions of a login flow, as the flow keeps them: with the context of its language type. A flow that
// reads no language ([`NoLocale`]) keeps a function of the earlier form behind one that drops the context
type AskPageFn<L> =
    Box<dyn Fn(crate::context::Login<L>, &str, Option<&crate::LocalUrl>) -> InvalidPage>;
type CodePageFn<L> = Box<dyn Fn(crate::context::Login<L>, crate::CodeRefused) -> InvalidPage>;
type LoginMessageFn<L> =
    Box<dyn Fn(crate::context::Login<L>, &crate::LoginCode) -> crate::LoginMessage>;
type LoginMemberFn = Box<dyn Fn(Deps, String) -> Boxed<std::result::Result<LoggedIn, Reject>>>;

/// [`EmailLogin`] marker: this page of the flow has not been given yet.
pub struct NoPage;
/// [`EmailLogin`] marker: this page of the flow was given.
pub struct WithPage;

/// Logging in with a one-time code sent by email, with no password stored. A set of routes, declared in the manifest
/// with [`App::email_login`]: the two pages the site gives, and the form behind each, which Hermet adds and runs.
///
/// ```ignore
/// .sessions(Sessions::kv(SESSIONS).members([MEMBER]))
/// .email_login(
///     EmailLogin::new(DB, MAIL)
///         .secret("LOGIN_KEY")    // a secret of the Worker: what is stored of a code needs it
///         .from_var("LOGIN_FROM") // the variable that holds the sender's address
///         // GET /login: the page with the field `email`. POST /login: the form, run by Hermet
///         .ask(Page::at("/login", pages::login::load).until_deploy(), pages::login::refused)
///         // GET /login/code: the page with the field `code`. POST /login/code: the form, run by Hermet
///         .code(Page::at("/login/code", pages::code::load).until_deploy(), pages::code::refused)
///         .message(login::message) // the email's subject and text
///         .member(login::member)   // who the address is, once its code was typed
///         .then("/account"),        // where a logged-in visitor goes
/// )
/// ```
///
/// 1. `POST` to the first form with `email`: a request is stored in D1, a code of six digits is sent to the address,
///    and the browser is sent (303) to the second page, with a cookie that holds the request's ID. An address that is
///    not one shows the site's page again (422). A field `next` (a same-site path) is where the visitor goes after
///    logging in, in place of `then`.
/// 2. `POST` to the second form with `code`: at the hourly client limit the response is plain text
///    (`429 Too Many Requests` with `Retry-After`). No try is used and the site's page is not rendered.
///    Otherwise the right code ends the request, the site's function says who the address
///    is, a session starts (`sessions().start`), and the browser is sent to `next` or `then`. A wrong code shows the
///    site's page again (422, [`crate::CodeRefused::Wrong`]); when there is no code to answer any more, the page says so
///    ([`crate::CodeRefused::Gone`]).
///
/// What holds, and the numbers: see [`crate::LOGIN_TABLES_SQL`] for the tables the site's migrations make, and the
/// constants `LOGIN_*`. The first form does the same for every address, so its answer does not say whether an
/// address is a member; the site's function is called only once the code of the address was typed.
///
/// Both pages are needed: an `EmailLogin` without `ask` or without `code` is another type, which `App::email_login` does
/// not take. Every other part is needed as well: `App::email_login` stops at startup when one is missing. So are sessions
/// (`App::sessions`, before or after `App::email_login`): without them both forms answer 500 before a code is counted,
/// sent or used.
///
/// On a site with languages, `.with_locale::<Lang>()`, right after `EmailLogin::new`, gives the flow the site's language
/// type `L`: the visitor stays in the language of the page they log in from (see [`EmailLogin::with_locale`]). A site
/// without languages writes `EmailLogin` without it.
pub struct EmailLogin<Ask = NoPage, Code = NoPage, L: SiteLocale = NoLocale> {
    db: crate::D1,
    mail: crate::Email,
    secret: Option<&'static str>,
    from_var: Option<&'static str>,
    ask: Option<(Page, AskPageFn<L>)>,
    code: Option<(Page, CodePageFn<L>)>,
    message: Option<LoginMessageFn<L>>,
    member: Option<LoginMemberFn>,
    then: Option<crate::LocalUrl>,
    minutes: u32,
    send_limits: Option<SendLimits>,
    limits: Vec<crate::Limit>,
    _pages: std::marker::PhantomData<(Ask, Code, fn() -> L)>,
}

impl EmailLogin {
    /// `db`: the D1 database that holds the requests and the counts (its migrations make `hermet::LOGIN_TABLES_SQL`
    /// and `hermet::LIMITS_TABLE_SQL`). `mail`: the binding that sends (`bindings::send_email()`), which must be
    /// allowed to send to any address.
    pub fn new(db: impl Into<crate::D1>, mail: impl Into<crate::Email>) -> Self {
        EmailLogin {
            db: db.into(),
            mail: mail.into(),
            secret: None,
            from_var: None,
            ask: None,
            code: None,
            message: None,
            member: None,
            then: None,
            minutes: crate::LOGIN_MINUTES,
            send_limits: None,
            limits: Vec::new(),
            _pages: std::marker::PhantomData,
        }
    }
}

impl<Ask, Code, L: SiteLocale> EmailLogin<Ask, Code, L> {
    /// The same flow at another stage of its two pages.
    fn stage<A, C>(self) -> EmailLogin<A, C, L> {
        EmailLogin {
            db: self.db,
            mail: self.mail,
            secret: self.secret,
            from_var: self.from_var,
            ask: self.ask,
            code: self.code,
            message: self.message,
            member: self.member,
            then: self.then,
            minutes: self.minutes,
            send_limits: self.send_limits,
            limits: self.limits,
            _pages: std::marker::PhantomData,
        }
    }
}

#[cfg(feature = "locales")]
impl EmailLogin<NoPage, NoPage, NoLocale> {
    /// The site's language type, given once, right after `EmailLogin::new`: `.with_locale::<Lang>()`, with the `Lang` of
    /// `.locales()`. The flow keeps the visitor in the language of the page they log in from:
    ///
    /// - the functions given to `ask`, `code` and `message` take a [`crate::context::Login<Lang>`] first, with the
    ///   language of the form the visitor sent (`ctx.locale()`), and show their page in it (`ctx.invalid_page(&view)`);
    /// - the address and the email that carries the code are in the language of the form that sent the address, and so
    ///   is the code page the browser is sent to (`/ja/login/code`);
    /// - a code is checked in the language of the form that sent it, and the visitor goes to `next`, as it was sent, or
    ///   to the page of `then` in that language (`/ja/account`).
    ///
    /// Both forms keep one URL each, the path of their page without a language (`/login`, `/login/code`): the pages of
    /// every language send their form there, with `{hermet:lang-field}`. The Gate refuses with 400 a form whose field
    /// is missing, empty, sent twice, or not one of the site's languages, before a code is counted, sent or used.
    ///
    /// A flow with another language type than the site's, and a flow with a language on a site without languages, do not
    /// compile (`App::email_login`). Without `with_locale`, a site with languages has a flow in its default language (see
    /// [`App::email_login`]).
    ///
    /// Stops at startup when `message` was given before it: give `with_locale` first, so that `message` takes the language.
    ///
    /// The closures need no types: the language type was given once.
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// use hermet::{EmailLogin, LoginMessage, Page, WithPage};
    /// fn flow(ask: Page, code: Page) -> EmailLogin<WithPage, WithPage, Lang> {
    ///     EmailLogin::new(hermet::D1::binding("DB"), hermet::Email::binding("MAIL"))
    ///         .with_locale::<Lang>()
    ///         .ask(ask, |ctx, typed, _next| { let _ = (ctx.locale(), typed.len()); unimplemented!() })
    ///         .code(code, |ctx, _why| { let _ = ctx.locale(); unimplemented!() })
    ///         .message(|ctx, code| LoginMessage::new(ctx.locale().tag(), code.digits().to_string()))
    /// }
    /// fn add(app: hermet::App<Lang>, flow: EmailLogin<WithPage, WithPage, Lang>) -> hermet::App<Lang> {
    ///     app.email_login(flow)
    /// }
    /// ```
    ///
    /// A flow of another language type than the site's does not compile:
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// use hermet::{EmailLogin, WithPage};
    /// fn add(app: hermet::App<Lang>, flow: EmailLogin<WithPage, WithPage, Other>) -> hermet::App<Lang> {
    ///     app.email_login(flow)
    /// }
    /// ```
    ///
    /// Nor a flow with a language on a site without languages:
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// use hermet::{EmailLogin, WithPage};
    /// fn add(app: hermet::App, flow: EmailLogin<WithPage, WithPage, Lang>) -> hermet::App {
    ///     app.email_login(flow)
    /// }
    /// ```
    ///
    /// Nor a function that does not take the language, once the flow has one:
    ///
    /// ```compile_fail,E0593
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// fn refused(_typed: &str, _next: Option<&hermet::LocalUrl>) -> hermet::InvalidPage { unimplemented!() }
    /// fn flow(ask: hermet::Page) {
    ///     let _ = hermet::EmailLogin::new(hermet::D1::binding("DB"), hermet::Email::binding("MAIL")).with_locale::<Lang>().ask(ask, refused);
    /// }
    /// ```
    pub fn with_locale<L: Locale>(self) -> EmailLogin<NoPage, NoPage, L> {
        assert!(self.message.is_none(), "EmailLogin::with_locale comes after message here: give with_locale first, right after EmailLogin::new, so that the function given to message takes the language (context::Login<Lang>)");
        EmailLogin {
            db: self.db,
            mail: self.mail,
            secret: self.secret,
            from_var: self.from_var,
            ask: None,
            code: None,
            message: None,
            member: self.member,
            then: self.then,
            minutes: self.minutes,
            send_limits: self.send_limits,
            limits: self.limits,
            _pages: std::marker::PhantomData,
        }
    }
}

#[cfg(not(feature = "locales"))]
impl EmailLogin<NoPage, NoPage, NoLocale> {
    /// The site's language type: for a site built with the Cargo feature `locales`.
    pub fn with_locale<L: Locale>(self) -> Self
    where
        L: crate::locale::LocalesFeature,
    {
        self
    }
}

impl<Code> EmailLogin<NoPage, Code, NoLocale> {
    /// The first page and its form. `page` answers `GET` and holds a form that sends `POST` to the page's own path
    /// with the field `email` (and optionally `next`, where to go after logging in: the login redirect puts it in the
    /// page's query, and the page's form sends it on). Hermet adds that form and runs it. `refused` makes the page
    /// shown again (422) when what was typed is not an address; it gets what was typed and the `next` that was sent,
    /// when that is a same-site path, to put back into the form.
    ///
    /// The page must be one a guest can open at one path: a path with `{param}` or a page with `only_for` stops at
    /// startup.
    pub fn ask<F: Fn(&str, Option<&crate::LocalUrl>) -> InvalidPage + 'static>(
        mut self,
        page: Page,
        refused: F,
    ) -> EmailLogin<WithPage, Code> {
        login_page_check("ask", &page);
        self.ask = Some((page, Box::new(move |_, typed, next| refused(typed, next))));
        self.stage()
    }
}

#[cfg(feature = "locales")]
impl<Code, L: Locale> EmailLogin<NoPage, Code, L> {
    /// The first page and its form, as [`EmailLogin::ask`] of a flow without a language. `refused` takes the context of
    /// the form that sent the address first: `fn refused(ctx: context::Login<Lang>, typed: &str, next: Option<&LocalUrl>)`,
    /// and shows the page in its language (`ctx.invalid_page(&view)`). The page can be one in every language, one marked
    /// `.only_in(…)`, or one marked `.unlocalized()`.
    pub fn ask<Lp, F>(mut self, page: Page<Lp>, refused: F) -> EmailLogin<WithPage, Code, L>
    where
        Lp: crate::locale::PageOf<L>,
        F: Fn(crate::context::Login<L>, &str, Option<&crate::LocalUrl>) -> InvalidPage + 'static,
    {
        let page: Page = page.retyped();
        login_page_check("ask", &page);
        self.ask = Some((page, Box::new(refused)));
        self.stage()
    }
}

impl<Ask> EmailLogin<Ask, NoPage, NoLocale> {
    /// The second page and its form. `page` answers `GET` (the first form sends the browser there) and holds a form
    /// that sends `POST` to the page's own path with the field `code`. Hermet adds that form and runs it. `refused`
    /// makes the page shown again (422) for a wrong code and for a code that is gone.
    ///
    /// The page must be one a guest can open at one path, as for [`EmailLogin::ask`].
    pub fn code<F: Fn(crate::CodeRefused) -> InvalidPage + 'static>(
        mut self,
        page: Page,
        refused: F,
    ) -> EmailLogin<Ask, WithPage> {
        login_page_check("code", &page);
        self.code = Some((page, Box::new(move |_, why| refused(why))));
        self.stage()
    }
}

impl<Ask, Code> EmailLogin<Ask, Code, NoLocale> {
    /// The email that carries the code: its subject and its plain text, from the code and the minutes it can be used.
    pub fn message<F: Fn(&crate::LoginCode) -> crate::LoginMessage + 'static>(
        mut self,
        message: F,
    ) -> Self {
        self.message = Some(Box::new(move |_, code| message(code)));
        self
    }
}

#[cfg(feature = "locales")]
impl<Ask, L: Locale> EmailLogin<Ask, NoPage, L> {
    /// The second page and its form, as [`EmailLogin::code`] of a flow without a language. `refused` takes the context
    /// of the form that sent the code first: `fn refused(ctx: context::Login<Lang>, why: CodeRefused)`.
    pub fn code<Lp, F>(mut self, page: Page<Lp>, refused: F) -> EmailLogin<Ask, WithPage, L>
    where
        Lp: crate::locale::PageOf<L>,
        F: Fn(crate::context::Login<L>, crate::CodeRefused) -> InvalidPage + 'static,
    {
        let page: Page = page.retyped();
        login_page_check("code", &page);
        self.code = Some((page, Box::new(refused)));
        self.stage()
    }
}

#[cfg(feature = "locales")]
impl<Ask, Code, L: Locale> EmailLogin<Ask, Code, L> {
    /// The email that carries the code, in the language of the form that sent the address:
    /// `fn message(ctx: context::Login<Lang>, code: &LoginCode) -> LoginMessage`.
    pub fn message<
        F: Fn(crate::context::Login<L>, &crate::LoginCode) -> crate::LoginMessage + 'static,
    >(
        mut self,
        message: F,
    ) -> Self {
        self.message = Some(Box::new(message));
        self
    }
}

impl<Ask, Code, L: SiteLocale> EmailLogin<Ask, Code, L> {
    /// The name of a secret of the Worker (a long random value; locally a line of `.dev.vars`). What is stored of a
    /// code is an HMAC under it, so that the database alone cannot be used to log in. Changing it ends the requests
    /// that are open. Only Hermet reads it: `Bindings` refuses the name to the site's code. An empty value is
    /// refused (500).
    pub fn secret(mut self, name: &'static str) -> Self {
        self.secret = Some(name);
        self
    }

    /// The name of the variable that holds the address the codes are sent from (an address the binding may send from).
    pub fn from_var(mut self, name: &'static str) -> Self {
        self.from_var = Some(name);
        self
    }

    /// Who an address is. Called once the code sent to the address was typed, with the address (trimmed, lower case).
    /// A site anyone may join makes the member here when the address is new; a site by invitation answers
    /// `Err(Reject::Forbidden)`, or `Err(Reject::Invalid(..))` with a page of its own, for an address it does not know.
    /// The code is used either way.
    pub fn member<F, Fut>(mut self, member: F) -> Self
    where
        F: Fn(Deps, String) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<LoggedIn, Reject>> + 'static,
    {
        self.member = Some(Box::new(move |deps, address| {
            Box::pin(member(deps, address))
        }));
        self
    }

    /// Where the browser goes once logged in, when the first form named no `next`.
    pub fn then(mut self, path: &str) -> Self {
        self.then = Some(crate::LocalUrl::new(path).unwrap_or_else(|| {
            panic!("EmailLogin::then: the path must be a same-site path: {path:?}")
        }));
        self
    }

    /// For how many minutes a code can be used (default 10; from 1 to 60).
    /// A session counts from the code request for revocation and expiry. Let outstanding codes
    /// expire before changing this setting, since the request time is derived from the expiry.
    pub fn minutes(mut self, minutes: u32) -> Self {
        assert!(
            (1..=60).contains(&minutes),
            "EmailLogin::minutes must be between 1 and 60 (got {minutes})"
        );
        self.minutes = minutes;
        self
    }

    /// Also cap codes per address per UTC day and requests for codes per source
    /// per clock hour (one IPv4 address or IPv6 /64). A full hourly wrong-answer
    /// count for an address pauses new sends without invalidating outstanding codes.
    /// Keep a separate entrance limit on both forms with `limit`.
    pub fn send_limits(mut self, per_address_per_day: u32, per_network_per_hour: u32) -> Self {
        assert!(
            per_address_per_day > 0 && per_network_per_hour > 0,
            "EmailLogin::send_limits needs two positive counts"
        );
        self.send_limits = Some(SendLimits {
            per_address_per_day,
            per_network_per_hour,
        });
        self
    }

    /// A limit at the entrance of both forms, as `Form::limit`: a brake per client keeps a flood from D1 and from
    /// the sender. The numbers that must hold (codes per address, wrong codes) are counted by the flow itself.
    pub fn limit(mut self, limit: crate::Limit) -> Self {
        self.limits.push(limit);
        self
    }
}

#[derive(Clone, Copy)]
struct SendLimits {
    per_address_per_day: u32,
    per_network_per_hour: u32,
}

fn login_source(ip: Option<&str>) -> String {
    use std::net::{IpAddr, Ipv6Addr};
    match ip
        .and_then(|s| s.parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
    {
        Some(IpAddr::V4(ip)) => ip.to_string(),
        Some(IpAddr::V6(ip)) => {
            format!("{}/64", Ipv6Addr::from(u128::from(ip) & (u128::MAX << 64)))
        }
        None => "unknown".into(),
    }
}

fn wrong_address_key(address: &str) -> String {
    format!("hermet login wrong code for {address}")
}

/// A page of a login flow must be one a guest can open, at one path: the form behind it is sent to that path, and
/// the first form sends the browser to the second page. Stops when the manifest is built otherwise.
fn login_page_check(method: &str, page: &Page) {
    let path = page.pattern.source();
    assert!(!page.pattern.has_params(), "EmailLogin::{method}: the page's path must have no {{param}} (the form behind the page is sent to that one path): {path}");
    assert!(page.only_for.is_none(), "EmailLogin::{method}: the page at {path} has only_for, so a guest who is logging in could not open it. Take only_for off the page");
}

/// What the two forms of an [`EmailLogin`] need, once `App::email_login` took the pages out: the paths stay, the pages
/// are routes of the `App`.
struct LoginFlow<L: SiteLocale> {
    db: crate::D1,
    mail: crate::Email,
    secret: &'static str,
    from_var: &'static str,
    ask_page: AskPageFn<L>,
    code_page: CodePageFn<L>,
    /// The second page's path: where the first form sends the browser
    code_path: crate::LocalUrl,
    message: LoginMessageFn<L>,
    member: LoginMemberFn,
    then: crate::LocalUrl,
    minutes: u32,
    send_limits: Option<SendLimits>,
    /// On a site with languages, the code page and the page of `then` in each language: made when the manifest is
    /// complete (`__erase_app`), since the page of `then` may be added after the flow
    #[cfg(feature = "locales")]
    urls: LoginUrls,
}

/// The pages a login flow sends the browser to, in each language of the site, in the order of `Locale::ALL`
#[cfg(feature = "locales")]
type LoginUrls = std::rc::Rc<std::cell::OnceCell<LoginTargets>>;

#[cfg(feature = "locales")]
struct LoginTargets {
    /// The index of the site's default language: a flow without a language is in it
    default: usize,
    code: InLanguages,
    then: InLanguages,
    /// Reads the record of the languages a list's URLs were written in (`LoginHooks::listed_url`)
    listed: fn(&str, PageLangs, usize) -> Option<String>,
}

/// A page a login flow sends the browser to, in the site's languages ([`in_languages`]).
#[cfg(feature = "locales")]
enum InLanguages {
    /// Its URL in each language, in the order of `Locale::ALL`
    Each(Vec<crate::LocalUrl>),
    /// A page generated from a list: the languages its URL was written in are in the Worker's record, read when the
    /// browser is sent there. `path` without its query and fragment (`rest`) and without a `/` at its end, and the URL
    /// as it was written, for when the record gives none
    Listed {
        path: String,
        rest: String,
        langs: PageLangs,
        written: crate::LocalUrl,
    },
}

#[cfg(feature = "locales")]
impl LoginTargets {
    /// The code page in the language at `index` (`None`: a flow without a language, the default language's)
    fn code_at(&self, index: Option<usize>) -> crate::LocalUrl {
        self.code.at(index.unwrap_or(self.default), self.listed)
    }

    /// The page of `then` in the language at `index`, as [`LoginTargets::code_at`]
    fn then_at(&self, index: Option<usize>) -> crate::LocalUrl {
        self.then.at(index.unwrap_or(self.default), self.listed)
    }
}

#[cfg(feature = "locales")]
impl InLanguages {
    fn at(
        &self,
        index: usize,
        listed: fn(&str, PageLangs, usize) -> Option<String>,
    ) -> crate::LocalUrl {
        match self {
            InLanguages::Each(urls) => urls[index].clone(),
            InLanguages::Listed {
                path,
                rest,
                langs,
                written,
            } => listed(path, *langs, index)
                .and_then(|url| crate::LocalUrl::new(&format!("{url}{rest}")))
                .unwrap_or_else(|| written.clone()),
        }
    }
}

impl<L: SiteLocale> LoginFlow<L> {
    /// The code page in the language at `index` of the site's languages (`None`: the default language), as the paths were
    /// written on a site without languages.
    #[cfg_attr(not(feature = "locales"), allow(unused_variables))]
    fn code_to(&self, index: Option<usize>) -> crate::LocalUrl {
        #[cfg(feature = "locales")]
        if let Some(urls) = self.urls.get() {
            return urls.code_at(index);
        }
        self.code_path.clone()
    }

    /// The page of `then` in the language at `index`, as [`LoginFlow::code_to`].
    #[cfg_attr(not(feature = "locales"), allow(unused_variables))]
    fn then_to(&self, index: Option<usize>) -> crate::LocalUrl {
        #[cfg(feature = "locales")]
        if let Some(urls) = self.urls.get() {
            return urls.then_at(index);
        }
        self.then.clone()
    }
}

/// The language types of login flows a site with the language type `Site` takes (`App::email_login`): a flow that reads
/// no language (`EmailLogin::new` alone), and, on a site with languages, one declared `.with_locale::<Site>()`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "an EmailLogin of language type `{Self}` cannot be added to an `App<{Site}>`",
    label = "the login flow's language type is not the site's",
    note = "a flow declared `.with_locale::<Lang>()` is added to the `App<Lang>` that `.locales()` made, with the same `Lang`; a site without languages declares no `with_locale`"
)]
pub trait LoginOf<Site>: LoginLocale {}
impl<S: SiteLocale> LoginOf<S> for NoLocale {}
#[cfg(feature = "locales")]
impl<L: Locale> LoginOf<L> for L {}

/// How the two forms of a login flow read the language, as any form does ([`FormLocale`]).
#[doc(hidden)]
pub trait LoginLocale: FormLocale {
    /// The index of the language in the site's languages, for [`LoginFlow::code_to`]
    #[doc(hidden)]
    fn login_index(locale: Self::Current) -> Option<usize>;
}

impl LoginLocale for NoLocale {
    fn login_index(_: ()) -> Option<usize> {
        None
    }
}

#[cfg(feature = "locales")]
impl<L: Locale> LoginLocale for L {
    fn login_index(locale: L) -> Option<usize> {
        Some(usize::from(crate::locale::locale_index(locale).index))
    }
}

/// The flow's secret. Read from the Worker directly: `Bindings` refuses the name to the site's code (as it does a
/// webhook's signing secret), so a handler or a Server Island cannot give it away. An empty value is refused (500):
/// an HMAC under an empty key would protect nothing.
fn login_secret<L: SiteLocale>(
    flow: &LoginFlow<L>,
    deps: &Deps,
) -> std::result::Result<String, Reject> {
    let name = flow.secret;
    let secret = deps.bindings.env.secret(name)?.to_string();
    if secret.is_empty() {
        return Err(Reject::Internal(Error::RustError(format!(
            "login: the secret {name} is empty"
        ))));
    }
    Ok(secret)
}

/// The first form of [`EmailLogin`]: stores a request and sends its code. The same work for every address. `locale`:
/// the language of the form, for its page, the email and the code page.
async fn login_ask<L: LoginLocale>(
    flow: std::rc::Rc<LoginFlow<L>>,
    deps: Deps,
    locale: L::Current,
    form: FormData,
) -> std::result::Result<Redirect, Reject> {
    // Without sessions the second form could not log anyone in: stop before a code is counted and sent
    deps.sessions().declared()?;
    let typed = form.get("email").unwrap_or_default();
    // Only a same-site path is kept, and only that is given back to the page
    let next = form.get("next").and_then(crate::LocalUrl::new);
    let Some(address) = crate::login_address(typed) else {
        let page = &flow.ask_page;
        return Err(Reject::Invalid(page(
            crate::context::Login { locale },
            typed,
            next.as_ref(),
        )));
    };
    let secret = login_secret(&flow, &deps)?;
    let from = deps.bindings.var(flow.from_var)?;
    // Before anything is stored or sent: the inbox is what this number protects, and with it the number of codes that
    // can be guessed at for one address
    let now = now_secs();
    let destination = format!("hermet login code to {address}");
    if let Some(limits) = flow.send_limits {
        // Count validated requests at the source even when the destination is full.
        let network = format!(
            "hermet login code from {}",
            login_source(deps.ip.as_deref())
        );
        login_send_place(
            &deps,
            flow.db,
            limits.per_network_per_hour,
            crate::Per::Hour,
            &network,
            now,
        )
        .await?;
        // Only pause issuance. Each outstanding request keeps its own tries and expiry.
        let hour = crate::ExactWindow::at(now, crate::Per::Hour);
        let wrong = crate::limit::Source::Login.hash(&wrong_address_key(&address));
        let full = async {
            deps.bindings.d1(flow.db)?.prepare("SELECT count FROM hermet_limits WHERE period = ?1 AND window = ?2 AND key = ?3 AND count >= ?4")
                .bind(&[JsValue::from(hour.period as f64), JsValue::from(hour.window as f64), JsValue::from(wrong), JsValue::from(crate::LOGIN_WRONG_PER_HOUR)])?
                .first::<serde_json::Value>(None).await
        }.await.map_err(|e| login_limit_error(flow.db, e))?;
        if full.is_some() {
            return Err(Reject::RetryAfter(hour.seconds_left));
        }
    }
    login_send_place(
        &deps,
        flow.db,
        crate::LOGIN_CODES_PER_HOUR,
        crate::Per::Hour,
        &destination,
        now,
    )
    .await?;
    if let Some(limits) = flow.send_limits {
        login_send_place(
            &deps,
            flow.db,
            limits.per_address_per_day,
            crate::Per::Day,
            &destination,
            now,
        )
        .await?;
    }

    let id = crate::session_id_from(&random_16()?);
    let digits = loop {
        if let Some(digits) = crate::login_code_from(&random_16()?) {
            break digits;
        }
    };
    let key = crate::login_request_key(&id);
    let now = now_secs();
    let db = deps.bindings.d1(flow.db)?;
    let store = vec![
        db.prepare(crate::LOGIN_SWEEP_ANSWERS_SQL)
            .bind(&[JsValue::from(now as f64)])?,
        db.prepare(crate::LOGIN_SWEEP_SQL)
            .bind(&[JsValue::from(now as f64)])?,
        db.prepare(crate::LOGIN_ASK_SQL).bind(&[
            JsValue::from(key.as_str()),
            JsValue::from(address.as_str()),
            JsValue::from((now + flow.minutes as u64 * 60) as f64),
            next.as_ref()
                .map_or(JsValue::NULL, |n| JsValue::from(n.as_str())),
        ])?,
        db.prepare(crate::LOGIN_ANSWER_SQL).bind(&[
            JsValue::from(key.as_str()),
            JsValue::from(crate::LOGIN_KIND_CODE),
            JsValue::from(crate::login_mac(
                &secret,
                &key,
                crate::LOGIN_KIND_CODE,
                &digits,
            )),
        ])?,
    ];
    db.batch(store).await.map_err(|e| login_d1_error(&e))?;

    let message = (flow.message)(
        crate::context::Login { locale },
        &crate::LoginCode::new(digits, flow.minutes),
    );
    let email = SendEmailBuilder::builder(&from, &address, &message.subject)
        .text(&message.text)
        .build();
    if let Err(error) = deps
        .bindings
        .email(flow.mail.name())?
        .send_with_builder(&email)
        .await
    {
        // The request cannot be answered: its code never left. The address is not logged
        login_drop(&db, &key).await;
        let code = worker::js_sys::Reflect::get(&error, &JsValue::from("code"))
            .ok()
            .and_then(|c| c.as_string())
            .unwrap_or_else(|| "no code".to_string());
        return Err(Reject::Internal(Error::RustError(format!(
            "login: the code was not sent ({code})"
        ))));
    }
    let to = flow.code_to(L::login_index(locale));
    let cookie = Cookie::new(&crate::login::login_cookie(), &id)
        .ok_or(Reject::BadRequest)?
        .max_age(flow.minutes * 60);
    Ok(Redirect::to(to).set_cookie(cookie))
}

/// The second form of [`EmailLogin`]: counts the answer, compares it, and on the right code uses the request and
/// starts the session. `locale`: the language of the form, for its page and the page of `then`.
async fn login_check<L: LoginLocale>(
    flow: std::rc::Rc<LoginFlow<L>>,
    deps: Deps,
    locale: L::Current,
    form: FormData,
) -> std::result::Result<Redirect, Reject> {
    #[derive(serde::Deserialize)]
    struct Tried {
        expires: u64,
        address: String,
        tries: u32,
        next: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Answer {
        mac: String,
    }
    #[derive(serde::Deserialize)]
    struct Used {
        #[allow(dead_code)]
        id: String,
    }
    // Without sessions the right code would be used and no one logged in: stop before an answer is counted
    deps.sessions().declared()?;
    let page = &flow.code_page;
    let refused =
        |why: crate::CodeRefused| Reject::Invalid(page(crate::context::Login { locale }, why));
    let Some(id) = deps
        .cookie(&crate::login::login_cookie())
        .filter(|id| crate::login_id_ok(id))
    else {
        return Err(refused(crate::CodeRefused::Gone));
    };
    // Not six digits: not an answer, and not counted
    let Some(typed) = crate::login_code_typed(form.get("code").unwrap_or_default()) else {
        return Err(refused(crate::CodeRefused::Wrong));
    };
    let secret = login_secret(&flow, &deps)?;
    let key = crate::login_request_key(&id);
    let db = deps.bindings.d1(flow.db)?;
    // Reserve a place before counting an answer. A refusal must not spend one of the request's five tries.
    // Concurrent checks share the same allowance. Only a wrong answer keeps its place.
    let now = now_secs();
    let hour = crate::ExactWindow::at(now, crate::Per::Hour);
    let client_key = format!(
        "hermet login wrong code from {}",
        deps.ip.as_deref().unwrap_or("unknown")
    );
    let limit = crate::Limit::exact(flow.db, crate::LOGIN_WRONG_PER_HOUR, crate::Per::Hour);
    // Release in the original window even if the hour changes during verification.
    let release = db.prepare("UPDATE hermet_limits SET count = count - 1 WHERE period = ?1 AND window = ?2 AND key = ?3 AND count > 0")
        .bind(&[JsValue::from(hour.period as f64), JsValue::from(hour.window as f64), JsValue::from(crate::limit::Source::Login.hash(&client_key))])?;
    if let Some(seconds) = login_limit_at(&deps, limit, &client_key, now).await? {
        return Err(Reject::RetryAfter(seconds));
    }

    // The answer is counted before it is compared, in the statement that checks the number
    let results = db
        .batch(vec![
            db.prepare(crate::LOGIN_TRY_SQL).bind(&[
                JsValue::from(key.as_str()),
                JsValue::from(now_secs() as f64),
                JsValue::from(crate::LOGIN_CODE_TRIES),
            ])?,
            db.prepare(crate::LOGIN_READ_ANSWER_SQL).bind(&[
                JsValue::from(key.as_str()),
                JsValue::from(crate::LOGIN_KIND_CODE),
            ])?,
        ])
        .await
        .map_err(|e| login_d1_error(&e))?;
    let tried: Option<Tried> = results
        .first()
        .map(|r| r.results::<Tried>())
        .transpose()?
        .and_then(|rows| rows.into_iter().next());
    let answer: Option<Answer> = results
        .get(1)
        .map(|r| r.results::<Answer>())
        .transpose()?
        .and_then(|rows| rows.into_iter().next());
    let release_error = |e: Error| {
        console_error!(
            "login: cannot release the client reservation in {}: {e}",
            flow.db.name()
        );
        Reject::Unavailable
    };
    let Some(tried) = tried else {
        release.run().await.map_err(release_error)?;
        // Unknown, over, or out of answers. Nothing is removed here: an answer that was let in may still be on its
        // way to the statement that uses the request, and the last answer let in removes it (a request that is over
        // goes at the next sweep)
        return Err(refused(crate::CodeRefused::Gone));
    };
    let Some(answer) = answer else {
        release.run().await.map_err(release_error)?;
        // A request with nothing to compare with cannot be answered
        login_drop(&db, &key).await;
        return Err(refused(crate::CodeRefused::Gone));
    };

    let want = crate::login_mac(&secret, &key, crate::LOGIN_KIND_CODE, &typed);
    if !crate::constant_time_eq(want.as_bytes(), answer.mac.as_bytes()) {
        // Keep the client's place and count the wrong code for the address as before.
        let address_key = wrong_address_key(&tried.address);
        let over = login_limit_at(&deps, limit, &address_key, now).await?;
        if tried.tries >= crate::LOGIN_CODE_TRIES || over.is_some() {
            login_drop(&db, &key).await;
            console_warn!("login: a code was removed after wrong codes");
            return Err(refused(crate::CodeRefused::Gone));
        }
        return Err(refused(crate::CodeRefused::Wrong));
    }

    // The right code. The request is used by the statement that removes it: of two at once, one gets it
    let results = db
        .batch(vec![
            db.prepare(crate::LOGIN_USE_SQL)
                .bind(&[JsValue::from(key.as_str())])?,
            db.prepare(crate::LOGIN_DROP_ANSWERS_SQL)
                .bind(&[JsValue::from(key.as_str())])?,
            release,
        ])
        .await
        .map_err(|e| login_d1_error(&e))?;
    let used = results
        .first()
        .map(|r| r.results::<Used>())
        .transpose()?
        .unwrap_or_default();
    if used.is_empty() {
        return Err(refused(crate::CodeRefused::Gone));
    }
    // Include the time spent waiting for the code, using the D1 expiry in whole seconds.
    let mut sessions = deps.sessions().clone();
    sessions.decision_ms = sessions
        .decision_ms
        .min(code_requested_ms(tried.expires, flow.minutes));
    let logged_in = (flow.member)(deps.clone(), tried.address).await?;
    let values: Vec<(&str, &str)> = logged_in
        .values
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let session = sessions
        .start(logged_in.user, logged_in.member, &values)
        .await?;
    // `next` is the page the visitor was sent from, with its language: it is kept as it is
    let to = tried
        .next
        .as_deref()
        .and_then(crate::LocalUrl::new)
        .unwrap_or_else(|| flow.then_to(L::login_index(locale)));
    let done = Cookie::new(&crate::login::login_cookie(), "")
        .ok_or(Reject::BadRequest)?
        .max_age(0);
    Ok(Redirect::to(to).set_cookie(session).set_cookie(done))
}

async fn login_send_place(
    deps: &Deps,
    db: crate::D1,
    max: u32,
    per: crate::Per,
    key: &str,
    now: u64,
) -> std::result::Result<(), Reject> {
    deps.bindings.check(db.name()).map_err(Reject::Internal)?;
    match login_limit_at(deps, crate::Limit::exact(db, max, per), key, now).await? {
        Some(seconds) => Err(Reject::RetryAfter(seconds)),
        None => Ok(()),
    }
}

// Use the same clock reading for both counters and for the release on success.
async fn login_limit_at(
    deps: &Deps,
    limit: crate::Exact,
    key: &str,
    now: u64,
) -> std::result::Result<Option<u32>, Reject> {
    exact_passes_at(
        &deps.bindings.env,
        limit,
        crate::limit::Source::Login,
        key,
        now,
    )
    .await
    .map_err(|e| login_limit_error(limit.db(), e))
}

fn login_limit_error(db: crate::D1, error: Error) -> Reject {
    console_error!("login: a limit cannot be counted in {}: {error}", db.name());
    Reject::Unavailable
}

/// Removes a request and what answers it. A failure is logged and not passed on: the request ends at its time anyway.
async fn login_drop(db: &D1Database, key: &str) {
    let removed = async {
        let statements = vec![
            db.prepare(crate::LOGIN_USE_SQL)
                .bind(&[JsValue::from(key)])?,
            db.prepare(crate::LOGIN_DROP_ANSWERS_SQL)
                .bind(&[JsValue::from(key)])?,
        ];
        db.batch(statements).await.map(|_| ())
    };
    if let Err(e) = removed.await {
        console_error!("login: a request could not be removed: {e}");
    }
}

fn login_d1_error(e: &Error) -> Reject {
    Reject::Internal(Error::RustError(format!("login: {e} (the tables hermet_logins and hermet_login_answers come from the site's migrations: hermet::LOGIN_TABLES_SQL)")))
}

type ReadFn =
    Box<dyn Fn(GetDeps, Option<Session>, Query) -> Boxed<std::result::Result<Response, Reject>>>;

enum ApiHandle {
    Post(WriteFn, Caller),
    Get(ReadFn),
}

/// Who may call a POST API: what its path says.
enum Caller {
    /// Whoever asks (a path alone)
    Anyone,
    /// A logged-in user, and with a list one of these member types ([`logged_in`], [`only_for`])
    LoggedIn(Option<Vec<Member>>),
    /// Someone an application of Cloudflare Access let in ([`cloudflare_access`])
    Access(AccessGuard),
}

/// An API endpoint: [`Api::post`] (POST, JSON in and out) or [`Api::get`] at a path alone (GET, JSON). Callable only from
/// the same site, and never cached. [`Api::get`] at a path with who gets the answer is a [`CachedApi`] or a [`LoggedInApi`].
pub struct Api {
    pattern: Pattern,
    handle: ApiHandle,
    limits: Vec<crate::Limit>,
}

/// Values from a URL's query. For a GET API, its whole query (`slug=kenpo` in `/api/favorites?slug=kenpo`). For a Server
/// Island registered `with query(…)`, the names it declared from the page's query, and nothing else ([`crate::island_query`]).
pub struct Query(FormData);

impl Query {
    /// The first value.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name)
    }
}

/// What [`Api::post`] takes first: the path alone (whoever asks), or the path with who may call it: [`logged_in`],
/// [`only_for`] and [`cloudflare_access`].
///
/// `M` is inferred.
#[diagnostic::on_unimplemented(
    message = "`Api::post` cannot take this route with this handler",
    label = "not a route `Api::post` takes",
    note = "write the path (`\"/api/cart\"`: whoever asks, a guest too), `logged_in(\"/api/cart\")`, `only_for([EDITOR], \"/api/approve\")` or `cloudflare_access(STAFF, \"/api/price\")`",
    note = "`shared(…)` and `bundled(…)` are for an answer that is cached, and a POST is never cached"
)]
pub trait PostRoute<F, M = ()> {
    #[doc(hidden)]
    fn post_at(self, handle: F) -> Api;
}

impl<T: AsRef<str> + ?Sized, F, Fut, V> PostRoute<F, (Fut, V)> for &T
where
    F: Fn(context::ApiPost, ApiBody) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<Json<V>, Reject>> + 'static,
    V: serde::Serialize + 'static,
{
    fn post_at(self, handle: F) -> Api {
        let handle: WriteFn = Box::new(move |deps, session, body| {
            json_answer(handle(context::ApiPost::new(deps, session), ApiBody(body)))
        });
        Api {
            pattern: fixed_write_path(self.as_ref()),
            handle: ApiHandle::Post(handle, Caller::Anyone),
            limits: Vec::new(),
        }
    }
}

impl<F, Fut, V> PostRoute<F, (Fut, V)> for LoggedInRoute<'_>
where
    F: Fn(context::LoggedInApiPost, ApiBody) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<Json<V>, Reject>> + 'static,
    V: serde::Serialize + 'static,
{
    fn post_at(self, handle: F) -> Api {
        let handle: WriteFn = Box::new(move |deps, session, body| match session {
            Some(session) => json_answer(handle(
                context::LoggedInApiPost::new(deps, session),
                ApiBody(body),
            )),
            // The Gate has answered a guest before the body was read (`write`): this is not reached
            None => Box::pin(async { Err(Reject::Login) }),
        });
        Api {
            pattern: fixed_write_path(self.path),
            handle: ApiHandle::Post(handle, Caller::LoggedIn(self.only_for)),
            limits: Vec::new(),
        }
    }
}

impl<T: AsRef<str> + ?Sized, F, Fut, V> PostRoute<F, (Fut, V)> for AccessRoute<&T>
where
    F: Fn(context::AccessApiPost, ApiBody) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<Json<V>, Reject>> + 'static,
    V: serde::Serialize + 'static,
{
    fn post_at(self, handle: F) -> Api {
        let handle: WriteFn = Box::new(move |mut deps, _, body| match deps.access.take() {
            Some(identity) => json_answer(handle(
                context::AccessApiPost::new(deps, identity),
                ApiBody(body),
            )),
            // The Gate has answered everyone else before the body was read (`write`): this is not reached
            None => Box::pin(async { Err(Reject::Forbidden) }),
        });
        Api {
            pattern: fixed_write_path(self.path.as_ref()),
            handle: ApiHandle::Post(handle, Caller::Access(AccessGuard::new(self.app))),
            limits: Vec::new(),
        }
    }
}

/// The answer of a POST API from what its handler returns.
fn json_answer<V: serde::Serialize + 'static>(
    answer: impl Future<Output = std::result::Result<Json<V>, Reject>> + 'static,
) -> Boxed<std::result::Result<Response, Reject>> {
    Box::pin(async move {
        let json = answer.await?;
        json_reply(false, serde_json::to_string(&json.value), &json.cookies)
    })
}

/// Never met: `Api::get("/x", f).only_for([EDITOR])`, as 0.13.0 had it, says at compile time how it is written now.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`Api::only_for` has moved to the route",
    label = "the member types are written with the path",
    note = "before: `Api::get(\"/x\", handler).only_for([EDITOR])`",
    note = "after:  `Api::get(only_for([EDITOR], \"/x\"), handler)`, with `use hermet::only_for;` (`Api::post` in the same way)",
    note = "the handler takes `context::LoggedInApiGet` or `context::LoggedInApiPost`, whose `session()` is a `&Session`. A GET returns `Text::json(&value)?` for JSON"
)]
pub trait OnlyForIsOnTheRoute {}

impl Api {
    /// A JSON API that may change state (POST, `application/json`). The route says who may call it, and with it what the
    /// handler receives:
    ///
    /// | Written | Who | `ctx` |
    /// |---|---|---|
    /// | `"/api/vote"` | who asks, a guest too | [`context::ApiPost`]: the session is an `Option<&Session>` |
    /// | [`logged_in`]`("/api/cart")` | a logged-in user; a guest gets 401 | [`context::LoggedInApiPost`]: the session is a `&Session` |
    /// | [`only_for`]`([EDITOR], "/api/approve")` | these member types; a guest gets 401, another member type 403 | the same |
    /// | [`cloudflare_access`]`(STAFF, "/api/price")` | a person Cloudflare Access let in; anyone else gets 403 | [`context::AccessApiPost`]: the person is `ctx.identity()`, and there is no `session()` |
    ///
    /// The handler receives what it may do and, apart from it, what was sent ([`ApiBody`]):
    /// `async fn add(ctx: context::LoggedInApiPost, body: ApiBody) -> Result<Json<T>, Reject>`.
    ///
    /// ```
    /// use hermet::{only_for, logged_in, Api, Json, Member};
    /// const EDITOR: Member = Member::new("editor");
    /// # fn app(app: hermet::App) -> hermet::App {
    /// app.api(Api::post("/api/vote", |ctx, body| async move { Ok(Json::new((ctx.session().is_some(), body.json::<u32>()?))) }))
    ///     .api(Api::post(logged_in("/api/cart"), |ctx, body| async move { Ok(Json::new((ctx.session().user.id.clone(), body.json::<u32>()?))) }))
    ///     .api(Api::post(only_for([EDITOR], "/api/approve"), |ctx, _body| async move { Ok(Json::new(ctx.session().member.name())) }))
    /// # }
    /// ```
    ///
    /// Who may call it is decided right after the Origin check, before anything about the body is looked at, and the
    /// handler is not called for anyone else. The path is fixed, at `logged_in(…)`, `only_for(…)` and
    /// `cloudflare_access(…)` too: what the call is about goes in the body.
    pub fn post<M, F, R: PostRoute<F, M>>(route: R, handle: F) -> Api {
        route.post_at(handle)
    }

    /// Not a way to write it: says where the member types go ([`only_for`]).
    ///
    /// ```compile_fail,E0277
    /// use hermet::{Api, Member};
    /// const EDITOR: Member = Member::new("editor");
    /// let _ = Api::get("/report", |_ctx| async { Ok(1) }).only_for([EDITOR]);
    /// ```
    #[doc(hidden)]
    pub fn only_for<M: OnlyForIsOnTheRoute>(self, _members: M) -> Self {
        unreachable!("no type is OnlyForIsOnTheRoute")
    }

    /// An API for reading (GET). The route says who gets the answer, and with it what the handler receives:
    ///
    /// | Written | Who | `ctx` | The handler returns |
    /// |---|---|---|---|
    /// | `"/api/favorites"` | who asks, a guest too | [`context::ApiGet`]: the session is an `Option<&Session>` | a value, sent as JSON |
    /// | [`logged_in`]`("/receipt.pdf")` | a logged-in user | [`context::LoggedInApiGet`]: the session is a `&Session` | [`Text`] or [`File`] |
    /// | [`only_for`]`([EDITOR], "/report.csv")` | these member types | the same | the same |
    /// | [`cloudflare_access`]`(STAFF, "/orders.csv")` | a person Cloudflare Access let in | [`context::AccessApiGet`]: the person is `ctx.identity()` | the same |
    /// | [`shared`]`("/feed.xml")` | everyone, the same answer | [`context::SharedApiGet`]: no session, cookie or query | [`Text`] or [`File`] |
    /// | [`bundled`]`("/robots.txt")` | everyone, from what is in the Worker alone | [`context::BundledApiGet`] | [`Text`] |
    ///
    /// ```
    /// use hermet::{bundled, only_for, shared, logged_in, Api, Cache, File, FileKind, Member, Text};
    /// const EDITOR: Member = Member::new("editor");
    /// # fn app(app: hermet::App) -> hermet::App {
    /// app.api(Api::get("/api/hello", |ctx| async move { Ok(ctx.query().get("name").map(str::to_string)) }))
    ///     .api(Api::get(logged_in("/me.json"), |ctx| async move { Ok(Text::json(&ctx.session().user.id)?) }))
    ///     .api(Api::get(only_for([EDITOR], "/report.csv"), |_ctx| async { Ok(File::bytes(FileKind::Csv, b"id\n".to_vec())) }))
    ///     .api(Api::get(shared("/audio/{name}"), |ctx| async move {
    ///         Ok(File::r2(FileKind::Mpeg, "AUDIO", &format!("shared/{}.mp3", ctx.params().require("name")?)))
    ///     }).cache(Cache::Ttl(300)))
    ///     .api(Api::get(bundled("/robots.txt"), |_ctx| async { Ok(Text::plain("User-agent: *\n")) }).until_deploy())
    /// # }
    /// ```
    ///
    /// **`None`.** A `Text` or a `File` may be an `Option`: `None` is a 404. At a path alone the value is JSON, and an
    /// `Option` that is `None` is the JSON value `null`, with 200. A handler that returns nothing but `Ok(None)` says which
    /// it would have returned, `Ok(None::<Text>)`.
    ///
    /// At a path alone, and at `logged_in(…)`, `only_for(…)` and `cloudflare_access(…)`:
    ///
    /// - Runs only in the Gate. It does not go through the Shared Renderer, so it never enters Workers Cache. Responses,
    ///   refusals included, are `Cache-Control: private, no-store` and `X-Content-Type-Options: nosniff`
    /// - Same origin only (`Sec-Fetch-Site`, or `Origin` if absent). Everything else gets 403. No CORS headers
    /// - Values come in the query (`ctx.query()`; one that cannot be decoded is a 400). A path alone is fixed; the others may
    ///   have `{name}` parts (`ctx.params()`)
    /// - GETs also arrive from links, prefetching, and browser retries. **Recording views can go in a GET. Operations that need the user's intent,
    ///   such as purchases, contract changes, or granting permissions, go in a form or `Api::post`**. The context has no `sessions()` or `purge()` (it can write
    ///   through `bindings()`, which the type does not stop).
    ///   The handler returns no cookie
    /// - HEAD gets the same checks and the same headers (without a body)
    ///
    /// At `shared(…)` and `bundled(…)`, see [`CachedApi`]: any site may ask, and the cache is chosen in the manifest.
    pub fn get<M, F, R: ApiRoute<F, M>>(route: R, handle: F) -> R::At {
        route.get_at(handle)
    }

    /// A limit at the API's entrance (`Api::post` and `Api::get`): `Limit::brake(BRAKE).per_client()` or `.per_route()`.
    /// The Gate applies it after the Origin check and `only_for`, and for `Api::post` after the checks of the body's size
    /// and type from the headers, before the body is read. A call over the limit gets 429 and the handler is not called.
    /// Several limits are applied in the order written. A limit that names a binding the Worker does not have answers
    /// 500, with the reason in the log. A brake slows a flood down and does not hold a number (see [`crate::Limit::brake`]).
    pub fn limit(mut self, limit: crate::Limit) -> Self {
        self.limits.push(limit);
        self
    }

    fn is_get(&self) -> bool {
        matches!(self.handle, ApiHandle::Get(_))
    }
}

/// Turns a JSON string and cookies into an API response (shared by every `Api::post` and `Api::get`).
/// `private` is for GET (`Cache-Control: private, no-store`).
fn json_reply(
    private: bool,
    text: serde_json::Result<String>,
    cookies: &[Cookie],
) -> std::result::Result<Response, Reject> {
    let text = text.map_err(|e| Reject::Internal(Error::RustError(e.to_string())))?;
    let headers = write_headers()?;
    if private {
        headers.set("cache-control", "private, no-store")?;
    }
    headers.set("content-type", "application/json")?;
    for c in cookies {
        headers.append("set-cookie", &c.header_value())?;
    }
    Ok(Response::ok(text)?.with_headers(headers))
}

/// Reads the body. Stops reading and returns `None` as soon as it exceeds `limit` bytes (it does not load everything into memory before measuring).
/// Bytes that cannot be read as text are replaced, as in `Request::text`.
pub(crate) async fn read_limited(req: &mut Request, limit: usize) -> Result<Option<String>> {
    Ok(read_limited_bytes(req, limit)
        .await?
        .map(|buf| String::from_utf8_lossy(&buf).into_owned()))
}

/// Reads the body as raw bytes (webhook signatures are computed over the raw body).
async fn read_limited_bytes(req: &mut Request, limit: usize) -> Result<Option<Vec<u8>>> {
    // With no body (an empty form etc.), stream() returns an error, so check first
    if req.inner().body().is_none() {
        return Ok(Some(Vec::new()));
    }
    let mut stream = req.stream()?;
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if buf.len() + chunk.len() > limit {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(Some(buf))
}

/// Checks of manifest routes (plan chapter 14). A later route with the same shape is never chosen, and a route under a path Hermet uses
/// is either mistaken for an asset or unreachable, so both stop when the manifest is built. So does a route written at the URL of a file
/// in `public/` (`fixed_files`): Static Assets answers that URL before the Worker runs.
fn check_reserved(kind: &str, pattern: &Pattern) {
    assert!(!pattern.reserved(), "{kind} path {} is under a path reserved by Hermet (/assets/, /static/, /__hermet/). Use another path", pattern.source());
}

fn check_fixed_file(kind: &str, pattern: &Pattern, fixed_files: &[&'static str]) {
    if fixed_files.is_empty() || pattern.has_params() {
        return;
    }
    let source = pattern.source();
    if let Ok(idx) = fixed_files.binary_search(&source.as_str()) {
        panic!(
            "{}",
            crate::route::fixed_file_problem(kind, fixed_files[idx])
        );
    }
}

/// Paths for forms and APIs. Fixed paths only (`{param}` is not allowed). Handlers do not receive path values, so
/// if it were allowed, the values would be silently discarded (decided 2026-11-18 after a review comment; send values in the body).
pub(crate) fn fixed_write_path(pattern: &str) -> Pattern {
    let parsed = Pattern::parse(pattern);
    assert!(!parsed.has_params(), "{{param}} is not allowed in form and API paths (handlers do not receive path parameters; send the value in the body): {pattern}");
    parsed
}

pub(crate) fn write_headers() -> Result<Headers> {
    let headers = Headers::new();
    headers.set("cache-control", "no-store")?;
    headers.set("x-content-type-options", "nosniff")?;
    Ok(headers)
}

pub(crate) fn plain(status: u16, message: &str) -> Result<Response> {
    let headers = write_headers()?;
    headers.set("content-type", "text/plain; charset=utf-8")?;
    Ok(Response::ok(message)?
        .with_status(status)
        .with_headers(headers))
}

type Boxed<T> = Pin<Box<dyn Future<Output = T>>>;
type LoadFn<V> = Box<dyn Fn(Shared, RouteParams, Option<Member>) -> Boxed<Result<Option<V>>>>;
/// [`load_in_language`], as a hook of a site with languages
#[cfg(feature = "locales")]
type LoadPage = fn(
    Option<crate::locale::PageLocale>,
    &str,
    &std::sync::Arc<crate::locale::Available>,
    &LoadFn<Closed>,
    Shared,
    RouteParams,
    Option<Member>,
) -> Boxed<Result<Option<Closed>>>;
/// `None`: the Island leaves its placeholder as the Shared Renderer rendered it (only an Island that takes the query can)
type IslandFn = std::rc::Rc<
    dyn Fn(
        GetDeps,
        Option<Session>,
        RouteParams,
        Query,
        crate::locale::IslandLang,
    ) -> Boxed<Result<Option<String>>>,
>;

/// A Server Island. Runs in the Gate and streams after the Shared Renderer. Wired by the template that has its placeholder
/// (`hermet::template!(…, islands { … })`), when its page is put together (`.layout`, `.map`, `Page::at`).
#[derive(Clone)]
struct Island {
    name: &'static str,
    /// The names of the page's query this Island declared (`with query(…)`): it receives those and no others. Empty for
    /// an Island that takes no query
    query_keys: &'static [&'static str],
    render: IslandFn,
    /// The language type its context takes (`context::ServerIsland<Lang>`), and its name for the manifest's message:
    /// checked against the site's when the manifest is complete ([`__erase_app`]). `None` for an Island that takes none
    #[cfg(feature = "locales")]
    locale: Option<(std::any::TypeId, &'static str)>,
}

/// The contents of a page: Load and its Server Islands (plan 5.4). Defined in the page's file.
/// The App (manifest) only binds it to a path and does not know its contents.
///
/// `PageBody::new(load)` and the like return a `PageBody<V, …>` that remembers the view type `V` returned by Load.
/// A view that is a whole document (`DocumentTemplate`) is passed to `Page::at` as it is: the page is that document, with the
/// Server Islands registered here. A fragment is first put into the site's layout with `.map(f)` (`framed(…)` in the samples),
/// where `f` returns a whole document. That gives a rendered and closed `PageBody<Closed, …>` (the default: `PageBody`), with
/// the Server Islands kept. A `PageBody` of a fragment, or of rendered `Markup`, cannot be passed to the manifest, and `.map(f)`
/// whose `f` returns a fragment does not compile. (`.plain()`, which used to turn a whole document into a rendered body by hand,
/// is gone: 2026-11-26.)
///
/// There are two type markers.
/// - `K`: a Shared Renderer that is the same for everyone (or everyone allowed in) (`Everyone`), or a Shared Renderer per member type (`PerMember`)
/// - `D`: whether Load receives `Shared` (`Live`) or not (`Bundled`). Only `Bundled` can choose the until-deploy cache
///   (`.until_deploy()`) (plan chapter 6, D18)
///
/// | Load signature | Constructor | Closed type |
/// |---|---|---|
/// | `(ctx: context::Page)` | `PageBody::new` | `PageBody` |
/// | `(ctx: context::BundledPage)` | `PageBody::bundled` | `BundledPageBody` |
/// | `(ctx: context::MemberPage)` | `PageBody::per_member` | `MemberPageBody` |
/// | `(ctx: context::BundledMemberPage)` | `PageBody::per_member_bundled` | `BundledMemberPageBody` |
pub struct PageBody<V = Closed, K = Everyone, D = Live> {
    load: LoadFn<V>,
    per_member: bool,
    islands: Vec<Island>,
    /// What the page's templates write of its language on `<html>` ([`Islands::PAGE_LANGUAGE`], of each template wired)
    #[cfg(feature = "locales")]
    language: u8,
    _kind: std::marker::PhantomData<(K, D)>,
}

/// `PageBody` marker: a Shared Renderer that is the same for everyone (or everyone allowed in).
pub struct Everyone;
/// `PageBody` marker: a Shared Renderer per member type. Cannot be passed to the manifest until `only_for` is written.
pub struct PerMember;
/// `PageBody` marker: Load receives `Shared` (shared data outside the deploy).
pub struct Live;
/// `PageBody` marker: Load does not receive `Shared`. It can read only what is deployed with the code
/// (Rust constants, `include_str!`, module functions). Can choose the until-deploy cache.
pub struct Bundled;
/// The marker after being placed in the manifest (the stage where the kind no longer matters).
#[doc(hidden)]
pub struct Placed;

/// A `PageBody` for a page whose Load does not receive `Shared`. `V` is its view: [`Closed`] once put in the site's layout
/// (the default), or a view that is a whole document (`BundledPageBody<NoteView>`).
pub type BundledPageBody<V = Closed> = PageBody<V, Everyone, Bundled>;
/// A `PageBody` for a page with a Shared Renderer per member type (`V` as for `BundledPageBody`).
pub type MemberPageBody<V = Closed> = PageBody<V, PerMember, Live>;
/// A `PageBody` for a page with a Shared Renderer per member type whose Load does not receive `Shared` (`V` as for `BundledPageBody`).
pub type BundledMemberPageBody<V = Closed> = PageBody<V, PerMember, Bundled>;

impl<V: 'static, K, D> PageBody<V, K, D> {
    fn from_load(load: LoadFn<V>, per_member: bool) -> Self {
        PageBody {
            load,
            per_member,
            islands: Vec::new(),
            #[cfg(feature = "locales")]
            language: 0,
            _kind: std::marker::PhantomData,
        }
    }

    /// Adds the Islands that template `W` wires in its `islands { … }` block (prototype, 2026-11-26).
    fn wire_from<W: Islands>(mut self) -> Self {
        let mut registry = IslandRegistry::<OnPage>::with(self.islands);
        W::wire(&mut registry);
        self.islands = registry.islands;
        #[cfg(feature = "locales")]
        {
            self.language |= W::PAGE_LANGUAGE;
        }
        self
    }
}

/// The Server Islands of a page, as a template's `islands { … }` block registers them (`hermet::template!`; prototype,
/// 2026-11-26). The block is in the page's file, so the Islands stay on the page side.
///
/// `K` is where the Islands go: a page of the manifest ([`OnPage`]), or the page a form shows for input that was not
/// accepted ([`OnInvalidPage`]), which does not run an Island that takes a language yet (#302, part 6).
#[doc(hidden)]
pub struct IslandRegistry<K: IslandWiring = OnPage> {
    islands: Vec<Island>,
    _on: std::marker::PhantomData<K>,
}

impl<K: IslandWiring> IslandRegistry<K> {
    fn with(islands: Vec<Island>) -> Self {
        IslandRegistry {
            islands,
            _on: std::marker::PhantomData,
        }
    }
}

/// Where the Islands an [`IslandRegistry`] wires go.
#[doc(hidden)]
pub trait IslandWiring: 'static {
    /// Whether an Island that takes a language (`context::ServerIsland<Lang>`) can go there
    const LANGUAGES: bool;
}
/// The Islands of a page of the manifest.
#[doc(hidden)]
pub struct OnPage;
impl IslandWiring for OnPage {
    const LANGUAGES: bool = true;
}
/// The Islands of the page a form shows for input that was not accepted ([`InvalidPage`]).
#[doc(hidden)]
pub struct OnInvalidPage;
impl IslandWiring for OnInvalidPage {
    const LANGUAGES: bool = false;
}

/// Why an Island that takes a language is not on [`InvalidPage`] yet: the form's answer does not know the language of
/// the page it shows (#302, part 6). Stops the build of the code (`cargo build`, `hermet check --full`, `hermet
/// build`), when the function that makes the `InvalidPage` is built; `cargo check` does not build it.
#[cfg(feature = "locales")]
const INVALID_PAGE_LANGUAGE: &str = "a Server Island that takes a language (context::ServerIsland<Lang>, context::ServerIslandWithQuery<Lang>) is wired in a template given to InvalidPage::of or InvalidPage::in_layout, which have no language to give it. Show the page from a handler that takes the language (context::Form<Lang>, with ctx.invalid_page or ctx.invalid_page_in_layout), or a template whose Islands take no language";

/// The language type of an Island's context, as [`Island::locale`] keeps it: `None` for [`NoLocale`].
#[cfg(feature = "locales")]
const fn island_locale<L: SiteLocale>() -> Option<fn() -> (std::any::TypeId, &'static str)> {
    fn of<L: 'static>() -> (std::any::TypeId, &'static str) {
        (std::any::TypeId::of::<L>(), std::any::type_name::<L>())
    }
    if L::LOCALIZED {
        Some(of::<L>)
    } else {
        None
    }
}

impl<K: IslandWiring> IslandRegistry<K> {
    /// Registers `render` for the placeholder `data-island="{name}"`. The macro checked that the template has it. What
    /// `render` returns has no placeholders of its own ([`crate::EmbeddableTemplate`]): nothing would wire them (2026-11-27).
    ///
    /// The bounds are on the function itself, with no trait of Hermet's between: a function with other arguments, or that
    /// returns something else, is reported by the compiler as that.
    pub fn add<F, Fut, T, L>(&mut self, name: &'static str, render: F)
    where
        F: Fn(context::ServerIsland<L>) -> Fut + 'static,
        Fut: Future<Output = Result<T>> + 'static,
        T: crate::EmbeddableTemplate,
        L: SiteLocale,
    {
        #[cfg(feature = "locales")]
        const {
            assert!(K::LANGUAGES || !L::LOCALIZED, "{}", INVALID_PAGE_LANGUAGE)
        };
        // An Island registered without `with query(…)` reads no query
        let render: IslandFn = std::rc::Rc::new(move |deps, session, params, _query, lang| {
            let fut = render(context::ServerIsland::new(deps, session, params, lang));
            Box::pin(async move { Ok(Some(fut.await?.to_html())) })
        });
        self.islands.push(Island {
            name,
            query_keys: &[],
            #[cfg(feature = "locales")]
            locale: island_locale::<L>().map(|of| of()),
            render,
        });
    }

    /// Registers an Island that receives part of the page's query: `"articles": render with query("sort", "page")` in a
    /// template's `islands { … }` (plan 7.2; 2026-11-28). `render` receives the [`Query`] holding only the declared names
    /// (read pair by pair: a broken or over-long value is simply not there, never a 400), and returns `Ok(None)` to leave
    /// the placeholder as the Shared Renderer rendered it: the page's default content stays cached and is there without JS, and
    /// the Island replaces it only when the query asks for something else.
    ///
    /// The Shared Renderer still receives the path alone: the shared HTML is the same whatever the query, and only what this
    /// function returns depends on it.
    pub fn add_with_query<F, Fut, T, L>(
        &mut self,
        name: &'static str,
        query: &'static [&'static str],
        render: F,
    ) where
        F: Fn(context::ServerIslandWithQuery<L>) -> Fut + 'static,
        Fut: Future<Output = Result<Option<T>>> + 'static,
        T: crate::EmbeddableTemplate,
        L: SiteLocale,
    {
        #[cfg(feature = "locales")]
        const {
            assert!(K::LANGUAGES || !L::LOCALIZED, "{}", INVALID_PAGE_LANGUAGE)
        };
        let render: IslandFn = std::rc::Rc::new(move |deps, session, params, query, lang| {
            let fut = render(context::ServerIslandWithQuery {
                island: context::ServerIsland::new(deps, session, params, lang),
                query,
            });
            Box::pin(async move { Ok(fut.await?.map(|view| view.to_html())) })
        });
        self.islands.push(Island {
            name,
            query_keys: query,
            #[cfg(feature = "locales")]
            locale: island_locale::<L>().map(|of| of()),
            render,
        });
    }
}

/// Whether an Island's result holds bytes to send. An Island that keeps its placeholder (`Ok(None)`) gives none, and no
/// empty chunk goes into the response.
fn sends_something(fragment: &Result<Vec<u8>>) -> bool {
    !matches!(fragment, Ok(bytes) if bytes.is_empty())
}

/// The first name registered twice in a page's Islands, if any.
fn registered_twice(islands: &[Island]) -> Option<&'static str> {
    islands
        .iter()
        .enumerate()
        .find(|(i, island)| {
            islands[..*i]
                .iter()
                .any(|before| before.name == island.name)
        })
        .map(|(_, island)| island.name)
}

fn member_missing<V: 'static>() -> Boxed<Result<Option<V>>> {
    Box::pin(async {
        Err(Error::RustError(
            "a per_member page did not receive the member type".into(),
        ))
    })
}

impl<V: 'static> PageBody<V, Everyone, Live> {
    /// A Shared Renderer that is the same for everyone (for an `only_for` page, everyone allowed in). Load receives
    /// [`context::Page`]. `Ok(None)` is a 404.
    pub fn new<F, Fut>(load: F) -> Self
    where
        F: Fn(context::Page) -> Fut + 'static,
        Fut: Future<Output = Result<Option<V>>> + 'static,
    {
        Self::from_load(
            Box::new(move |shared, params, _member| {
                Box::pin(load(context::Page {
                    params,
                    shared,
                    here: (),
                }))
            }),
            false,
        )
    }
}

impl<V: 'static> PageBody<V, Everyone, Bundled> {
    /// A Shared Renderer that is the same for everyone, and Load does not receive `Shared`: it takes
    /// [`context::BundledPage`]. `.until_deploy()` can be chosen in the manifest.
    pub fn bundled<F, Fut>(load: F) -> Self
    where
        F: Fn(context::BundledPage) -> Fut + 'static,
        Fut: Future<Output = Result<Option<V>>> + 'static,
    {
        Self::from_load(
            Box::new(move |_shared, params, _member| {
                Box::pin(load(context::BundledPage { params, here: () }))
            }),
            false,
        )
    }
}

impl<V: 'static> PageBody<V, PerMember, Live> {
    /// A Shared Renderer per member type (plan 7.3). Load receives [`context::MemberPage`], with the member type, and there is
    /// one cache entry per member type.
    /// `.cache()` is not available until `.only_for()` is written in the manifest. It does not receive User.
    pub fn per_member<F, Fut>(load: F) -> Self
    where
        F: Fn(context::MemberPage) -> Fut + 'static,
        Fut: Future<Output = Result<Option<V>>> + 'static,
    {
        Self::from_load(
            Box::new(move |shared, params, member| match member {
                Some(member) => Box::pin(load(context::MemberPage {
                    params,
                    shared,
                    member,
                    here: (),
                })),
                None => member_missing(),
            }),
            true,
        )
    }
}

impl<V: 'static> PageBody<V, PerMember, Bundled> {
    /// A Shared Renderer per member type, and Load does not receive `Shared`: it takes [`context::BundledMemberPage`].
    pub fn per_member_bundled<F, Fut>(load: F) -> Self
    where
        F: Fn(context::BundledMemberPage) -> Fut + 'static,
        Fut: Future<Output = Result<Option<V>>> + 'static,
    {
        Self::from_load(
            Box::new(move |_shared, params, member| match member {
                Some(member) => Box::pin(load(context::BundledMemberPage {
                    params,
                    member,
                    here: (),
                })),
                None => member_missing(),
            }),
            true,
        )
    }
}

impl<V: 'static, K, D> PageBody<V, K, D> {
    /// Turns what Load returned into a whole HTML document and closes the body: what to put it in, and how, is decided by
    /// the site's function `f`, and Hermet knows nothing about the frame. `V` can be anything Load returns (plain data
    /// too); `f` returns a whole HTML document (`DocumentTemplate`): the body it gives (`PageBody<Closed, …>`) is a page as
    /// it will be served. The Server Islands registered on this body are kept, and the document's own (its template's
    /// `islands { … }`) are added.
    ///
    /// `f` returning a fragment, or `Markup`, does not compile: a page is never left without its `<head>`. A view that is a
    /// template with its own Islands goes in the layout with [`PageBody::layout`], which also wires those.
    pub fn map<U, M>(self, f: M) -> PageBody<Closed, K, D>
    where
        U: Template + DocumentTemplate,
        M: Fn(V) -> U + 'static,
    {
        let load = self.load;
        let f = std::rc::Rc::new(f);
        let load: LoadFn<Closed> = Box::new(move |shared, params, member| {
            let fut = load(shared, params, member);
            let f = f.clone();
            let language = writes_language::<U>();
            Box::pin(async move {
                Ok(fut
                    .await?
                    .map(|view| Closed(page_markup::<U>(language, &f(view)))))
            })
        });
        PageBody {
            load,
            per_member: self.per_member,
            islands: self.islands,
            #[cfg(feature = "locales")]
            language: self.language,
            _kind: std::marker::PhantomData,
        }
        .wire_from::<U>()
    }

    /// Puts a view that is a template in the site's layout `f` (prototype, 2026-11-26): `.map(f)`, and the view's own Server
    /// Islands (its template's `islands { … }`) are wired too, with the layout's. The page and its layout are one page: a
    /// placeholder name in both is stopped when this is instantiated, so `cargo build` (hermet build) stops it.
    ///
    /// `f` receives the view as a [`PageMain`]: it reads the view with `main.view()` and puts the rendered view in the layout
    /// with `main.into_markup()` (`Markup::of` refuses a view with placeholders; only this path, whose Islands `.layout`
    /// wires, renders one).
    pub fn layout<U, M>(self, f: M) -> PageBody<Closed, K, D>
    where
        V: Template,
        U: Template + DocumentTemplate,
        M: Fn(PageMain<V>) -> U + 'static,
    {
        const {
            assert!(
                crate::shared_placeholder_name(V::PLACEHOLDER_NAMES, U::PLACEHOLDER_NAMES).is_none(),
                "the page's template and its layout have a Server Island placeholder (data-island) with the same name: one name is one placeholder and one Island"
            )
        };
        // As .map, written out so that the view is given as a PageMain without one more closure around f
        let body = self.wire_from::<V>();
        let load = body.load;
        let f = std::rc::Rc::new(f);
        let load: LoadFn<Closed> = Box::new(move |shared, params, member| {
            let fut = load(shared, params, member);
            let f = f.clone();
            let language = writes_language::<U>();
            Box::pin(async move {
                Ok(fut
                    .await?
                    .map(|view| Closed(page_markup::<U>(language, &f(PageMain(view))))))
            })
        });
        PageBody {
            load,
            per_member: body.per_member,
            islands: body.islands,
            #[cfg(feature = "locales")]
            language: body.language,
            _kind: std::marker::PhantomData,
        }
        .wire_from::<U>()
    }
}

/// A page placed in the manifest: path, cache, allowed member types, and the page contents (PageBody).
/// After `Page::at(...)`, it cannot be passed to the manifest until `.cache(...)` or `.until_deploy()` is written (there is no default cache duration).
///
/// `Lc` is the page's language type, which [`App::page`] compares with the site's: [`NoLocale`] for a page whose `load`
/// reads no language (it is in every language of a site that has them, and on a site without), the site's language type
/// for a page whose `load` reads it (`context::Page<Lang>`), [`OnlyIn`](crate::OnlyIn) for one that says its languages
/// (`.only_in(…)`), and [`Unlocalized`] for a page marked `.unlocalized()`, with the language type its `load` reads.
pub struct Page<Lc = NoLocale> {
    limits: Vec<crate::Limit>,
    pattern: Pattern,
    body: PageBody<Closed, Placed, Placed>,
    cache: CachePolicy,
    not_found_ttl: u32,
    tags: fn(&RouteParams) -> Vec<String>,
    only_for: Option<Vec<Member>>,
    /// `.cloudflare_access(STAFF)`
    access: Option<AccessGuard>,
    redirect: Option<RedirectFn>,
    /// `Page::prerender` and `Page::prerender_each`: the URLs turned into HTML at build time. If present, the production Gate returns 404 without calling Load.
    ///
    /// **In the Worker (wasm32) only `is_some()` and which of the two it is mean anything.** `.prerender_each(paths)`
    /// stores a stand-in there that returns an empty list, and both store a stand-in `load` in `body` that returns an
    /// error, so that the Worker does not carry the pages ([`PageContents::into_unused_body`]). The real list and the
    /// real `load` exist natively, in the render program ([`App::write_prerendered`]). Code that needs the generated
    /// URLs in the Worker cannot take them from here.
    prerender: Option<Prerender>,
    /// `Page::canonical`: the page names its canonical URL itself (or says it has none).
    canonical: Option<CanonicalFn>,
    /// `Page::keep_across_deploys`: the version the site gave the page's HTML. `None`: the page's cache ends at the deploy.
    kept: Option<u32>,
    /// The page's `load` is marked `#[hermet::build_time]`: the Worker has no body for it.
    build_time: bool,
    /// A page generated at build time whose contents the Worker still carries (it was given as a `PageBody`). Read by
    /// the render program only, which runs natively.
    #[cfg(not(target_arch = "wasm32"))]
    generated_kept: bool,
    /// The languages the page is at, on a site with languages (`.only_in(…)`, `.unlocalized()`)
    #[cfg(feature = "locales")]
    langs: PageLangs,
    _locale: std::marker::PhantomData<fn() -> Lc>,
}

/// The `Page::canonical` function: the canonical URL of the page at these path values. `None`: the page has none.
pub type CanonicalFn = fn(&RouteParams) -> Option<Url>;

/// The `Page::prerender_each` function: returns the list of URLs to generate (`/guide/a/` becomes `guide/a/index.html`, `/about` becomes `about.html`).
pub type PrerenderFn = fn() -> Vec<String>;

/// The `Page::prerender_each_dated` function: returns the URLs to generate, each with the date its page last changed
/// when the site knows it.
pub type PrerenderDatedFn = fn() -> Vec<crate::PrerenderUrl>;

/// Which URLs of a page are generated at build time.
#[derive(Clone, Copy)]
enum Prerender {
    /// `.prerender()`: the page's own path, which has no `{param}` (checked when the page is added to the manifest).
    ThisPath,
    /// `.prerender_each(paths)`: each URL of the list. The Worker holds a stand-in and never reads it (see `Page::prerender`).
    Each(#[cfg_attr(target_arch = "wasm32", allow(dead_code))] PrerenderFn),
    /// `.prerender_each_dated(paths)`: as `Each`, each URL with the date its page last changed when there is one. Not
    /// in the Worker, which reads no list: there the page is `Each` with its stand-in, so `Page` is no larger for it.
    #[cfg(not(target_arch = "wasm32"))]
    EachDated(PrerenderDatedFn),
}

/// The `Page::redirect_with` function. Runs in the Gate before the Shared Renderer is called (plan 5.7, D30).
pub type RedirectFn = fn(Option<&Session>, &RouteParams) -> Go;

/// A page whose cache has not been chosen yet. `D` is whether Load receives `Shared` (`Live`) or not (`Bundled`).
///
/// `V` is the page's view. A page from a `PageBody` is already rendered and closed, and `V` is [`Closed`]. A page from a
/// `load` function passed to `Page::at` keeps the type of the view its `load` returns; choosing the cache (`.cache()`,
/// `.until_deploy()`, `.prerender()`) needs that view to be a whole HTML document ([`DocumentTemplate`]).
///
/// `L` is what the page is made of, as it was given to `Page::at`: a `PageBody`, or a `load` function that is still the
/// function itself ([`DirectLoad`]). The function is put behind a pointer only when the cache is chosen, because one
/// choice, `.prerender()`, does not keep it in the Worker (see [`PageContents`]).
pub struct PageAt<D = Live, V = Closed, L = PageBody<Closed, Placed, Placed>> {
    pattern: Pattern,
    body: L,
    only_for: Option<Vec<Member>>,
    _data: std::marker::PhantomData<(D, V)>,
}

/// What a [`PageAt`] holds until its cache is chosen: the third type parameter of `PageAt`.
///
/// A site names it only where it names the type of a page in progress, in a function of its own:
/// `fn with_site_cache<V: DocumentTemplate>(page: PageAt<Bundled, V, impl PageContents>) -> Page`. Hermet implements it
/// (for a `PageBody`, and for a `load` function given to `Page::at`); its methods are Hermet's and are not called by a site.
pub trait PageContents: Sized {
    /// The language type of the `load`'s context (`context::Page<Lang>`), or [`NoLocale`] for a `load` that reads none.
    #[doc(hidden)]
    type Locale: SiteLocale;

    /// The contents as the Shared Renderer calls them.
    #[doc(hidden)]
    fn into_body(self) -> PageBody<Closed, Placed, Placed>;

    /// The contents of a page generated at build time, as the Worker holds them. The Worker never renders such a page:
    /// Static Assets answers with the finished HTML, and for a URL that was not generated the Gate answers 404 without
    /// calling `load`. So a `load` function is dropped here and not referred to, and the linker leaves it, and every
    /// template only it uses, out of the Wasm (2026-11-30: 17 chapters of the website's guide were 200 KB of a Worker
    /// that could not serve them). The Server Islands of the view are kept: a page that has any is refused at startup,
    /// and that check counts them.
    ///
    /// What keeps the pages out, all three needed: this function does not touch the `load` function; `prerender` is
    /// inlined and does not use its `paths` on wasm32; nothing else in the Worker refers to either. No size is asserted;
    /// CI looks for a generated page's text in the Wasm of `examples/prerender-worker` (`ci.yml`).
    #[doc(hidden)]
    fn into_unused_body(self) -> PageBody<Closed, Placed, Placed> {
        self.into_body()
    }

    /// Whether a page made of this, generated at build time, is still in the Worker: `into_unused_body` could not leave
    /// it out. The render program says so for each such page ([`App::generated_pages_kept`]).
    #[doc(hidden)]
    const KEPT_WHEN_GENERATED: bool = false;

    /// Whether the page's `load` is marked `#[hermet::build_time]`: only a page generated at build time can have it
    /// ([`App::page`] refuses any other).
    #[doc(hidden)]
    const BUILD_TIME: bool = false;
}

/// What a `load` function given to `Page::at` returns when it is called: the future of an `async fn`, or what
/// `#[hermet::build_time]` makes of one ([`BuildTimeLoad`]), which says so in `BUILD_TIME`. Hermet implements it.
#[doc(hidden)]
pub trait LoadFuture {
    type Output;
    type Future: Future<Output = Self::Output> + 'static;
    const BUILD_TIME: bool = false;
    fn into_load_future(self) -> Self::Future;
}

impl<T: Future + 'static> LoadFuture for T {
    type Output = T::Output;
    type Future = T;
    fn into_load_future(self) -> T {
        self
    }
}

/// What a `load` marked `#[hermet::build_time]` returns. A site does not name it: `Page::at` takes the function, and
/// awaiting what it returns gives what the function was written to return.
///
/// It is not a future itself, which is how `Page::at` tells such a `load` from any other, and why a `PageBody` does
/// not take one (a page whose `load` exists only at build time has nothing a `PageBody` is for: no Server Island, no
/// member type).
pub struct BuildTimeLoad<T>(T);

impl<T: Future> std::future::IntoFuture for BuildTimeLoad<T> {
    type Output = T::Output;
    type IntoFuture = T;
    fn into_future(self) -> T {
        self.0
    }
}

impl<T: Future + 'static> LoadFuture for BuildTimeLoad<T> {
    type Output = T::Output;
    type Future = T;
    const BUILD_TIME: bool = true;
    fn into_load_future(self) -> T {
        self.0
    }
}

/// What `#[hermet::build_time]` writes around the function's body. `R` is the type the function was written to return.
#[doc(hidden)]
pub fn __build_time_load<R, T: Future<Output = R>>(load: T) -> BuildTimeLoad<T> {
    BuildTimeLoad(load)
}

/// What a `load` marked `#[hermet::build_time]` returns in the Worker, where its body is not compiled.
#[doc(hidden)]
pub fn __build_time_only(name: &str) -> Error {
    Error::RustError(format!("`{name}` is marked #[hermet::build_time]: it runs only at build time, in the render program, and its body is not in the Worker"))
}

impl PageContents for PageBody<Closed, Placed, Placed> {
    type Locale = NoLocale;
    fn into_body(self) -> PageBody<Closed, Placed, Placed> {
        self
    }
    // A PageBody holds its load behind a pointer from the moment it is made: there is nothing left to drop
    const KEPT_WHEN_GENERATED: bool = true;
}

/// A `load` function given to `Page::at`, not yet behind a pointer. `M` is the shape of its arguments and of what it
/// returns, as in [`IntoPageAt`].
#[doc(hidden)]
pub struct DirectLoad<F, M> {
    load: F,
    _shape: std::marker::PhantomData<M>,
}

/// What `.layout(f)` on a [`PageAt`] needs from the page's contents: its `load`, giving the view before it is rendered.
/// A `load` function given to `Page::at` has it ([`DirectLoad`]); a `PageBody` is already rendered and does not.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`.layout(f)` after `Page::at(…)` is for a page given as a `load` function or as `hermet::html!(…)`",
    note = "a `PageBody` is put in the layout before `Page::at`: `PageBody::new(load).layout(f)`. A page given as a `load` function can be written `Page::at(pattern, load).layout(f)` instead, for everyone or per member type"
)]
pub trait ViewLoad: Sized {
    type View: Template + 'static;
    /// As [`PageContents::Locale`].
    type Locale: SiteLocale;
    /// As [`PageContents::BUILD_TIME`], kept when the page is put in a layout.
    const BUILD_TIME: bool = false;
    /// Whether the `load` takes the member type: the page is then rendered once per member type, in the layout too.
    const PER_MEMBER: bool = false;
    fn into_view_load(self) -> LoadFn<Self::View>;
}

/// A `load` function given to `Page::at` and the site's layout function given to `.layout(f)`, neither behind a pointer
/// yet. `U` is the layout's document.
#[doc(hidden)]
pub struct LaidOut<L, M, U> {
    inner: L,
    layout: M,
    _document: std::marker::PhantomData<U>,
}

impl<L, M, U> PageContents for LaidOut<L, M, U>
where
    L: ViewLoad,
    U: Template + DocumentTemplate,
    M: Fn(PageMain<L::View>) -> U + 'static,
{
    type Locale = L::Locale;
    fn into_body(self) -> PageBody<Closed, Placed, Placed> {
        let load = self.inner.into_view_load();
        let f = std::rc::Rc::new(self.layout);
        let load: LoadFn<Closed> = Box::new(move |shared, params, member| {
            let fut = load(shared, params, member);
            let f = f.clone();
            let language = writes_language::<U>();
            Box::pin(async move {
                Ok(fut
                    .await?
                    .map(|view| Closed(page_markup::<U>(language, &f(PageMain(view))))))
            })
        });
        // The view's own Islands and the layout's, as PageBody::layout wires them
        PageBody::from_load(load, L::PER_MEMBER)
            .wire_from::<L::View>()
            .wire_from::<U>()
    }
    fn into_unused_body(self) -> PageBody<Closed, Placed, Placed> {
        // Neither `load` nor the layout's function is touched: both, and the templates only they use, stay out of the
        // Worker. The Islands are still wired, so that a generated page that has any is refused at startup
        let load: LoadFn<Closed> = Box::new(|_shared, _params, _member| {
            Box::pin(async {
                Err(Error::RustError(
                    "this page is generated at build time: its load is not in the Worker".into(),
                ))
            })
        });
        PageBody::from_load(load, L::PER_MEMBER)
            .wire_from::<L::View>()
            .wire_from::<U>()
    }
    const BUILD_TIME: bool = L::BUILD_TIME;
}

/// A page with a Shared Renderer per member type, at the stage where `only_for` has not been written. It has `.only_for()`,
/// and `.layout(f)` when it was given as a `load` function. Calling `.cache()` is a compile error (plan 7.3).
///
/// `L` is what the page is made of, as for [`PageAt`]: a `PageBody`, or a `load` function that is still the function
/// itself.
pub struct MemberPageAt<D = Live, V = Closed, L = PageBody<Closed, Placed, Placed>> {
    pattern: Pattern,
    body: L,
    _data: std::marker::PhantomData<(D, V)>,
}

impl<D, V, L> MemberPageAt<D, V, L> {
    /// The member types allowed into this page. A Shared Renderer per member type is cached once per member type.
    pub fn only_for(self, members: impl IntoIterator<Item = Member>) -> PageAt<D, V, L> {
        PageAt {
            pattern: self.pattern,
            body: self.body,
            only_for: Some(members.into_iter().collect()),
            _data: std::marker::PhantomData,
        }
    }
}

impl<D, V, L> MemberPageAt<D, V, L>
where
    V: Template + 'static,
    L: ViewLoad<View = V>,
{
    /// Puts the page per member type in the site's layout `f`, as [`PageAt::layout`] does for a page for everyone:
    /// `Page::at("/account", account::load).layout(layout).only_for([MEMBER]).cache(Cache::None)`. The page and its
    /// layout are rendered once per member type.
    pub fn layout<U, M>(self, f: M) -> MemberPageAt<D, U, LaidOut<L, M, U>>
    where
        U: Template + DocumentTemplate,
        M: Fn(PageMain<V>) -> U + 'static,
    {
        const {
            assert!(
                crate::shared_placeholder_name(V::PLACEHOLDER_NAMES, U::PLACEHOLDER_NAMES).is_none(),
                "the page's template and its layout have a Server Island placeholder (data-island) with the same name: one name is one placeholder and one Island"
            )
        };
        MemberPageAt {
            pattern: self.pattern,
            body: LaidOut {
                inner: self.body,
                layout: f,
                _document: std::marker::PhantomData,
            },
            _data: std::marker::PhantomData,
        }
    }
}

/// What can be passed to `Page::at`: a closed `PageBody`, or a `load` function (2026-11-25).
///
/// A `PageBody` that is the same for everyone becomes `PageAt`; one per member type becomes `MemberPageAt`. Its view is
/// either a whole document (rendered as it is) or already rendered into the site's layout with `.map(f)`.
///
/// A `load` function is an `async fn` that takes one context, or nothing: `load(ctx: context::Page)` (it reads the shared
/// data: such a page cannot be `.until_deploy()`), `load(ctx: context::BundledPage)`, `load(ctx: context::MemberPage)` and
/// `load(ctx: context::BundledMemberPage)` (the page is rendered once per member type, and needs `.only_for(…)` before the
/// cache is chosen), or `load()` for a page that needs none of what they have. It returns `Result<View>` or
/// `Result<Option<View>>` (`None` is a 404). The request, the session and `Deps` cannot be taken: what is per user goes in
/// a Server Island.
///
/// `M` only tells the kinds of `load` apart; it is inferred.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be registered as a page with `Page::at`",
    label = "not a page Hermet can register as it is",
    note = "a `PageBody` goes to `Page::at` as it is only when its view is a whole HTML document (`hermet::template!` made it from a template with `<head>…</head>` and then `<body>`); a fragment is put in the site's layout first, on the page side: `.map(layout)` (`framed(…)` in the samples), where `layout` returns a whole document",
    note = "a `PageBody` whose `load` returns rendered `Markup` is not a page: return the view, and let `.map(layout)` or the view's own whole-document template make the page",
    note = "a `load` function is an `async fn` that takes one context value (`ctx: context::Page`, `context::BundledPage`, `context::MemberPage` or `context::BundledMemberPage`), or nothing (`load()`); it returns `Result<View>` or `Result<Option<View>>`",
    note = "a closure goes with the kind of page on the path, and its argument needs no type: `Page::at(shared(\"/x\"), |ctx| async move {{ … }})`, or `bundled(…)`, `per_member(…)`, `per_member_bundled(…)`",
    note = "a `load` that took `Shared`, `RouteParams` or `Member` takes the context that has them: `ctx.shared()`, `ctx.params()`, `ctx.member()`",
    note = "a page's `load` cannot take the request, the session or `Deps`: its HTML is shared. Render what is per user in a Server Island"
)]
pub trait IntoPageAt<M = ()> {
    type At;
    #[doc(hidden)]
    fn into_page_at(self, pattern: Pattern) -> Self::At;
}

/// What `Page::at` takes first (#317): the path (`"/about"`), or the path with the kind of page (`shared("/products")`).
///
/// - The path alone takes a named `load` function, whose argument says the kind of page, a `load` without arguments,
///   `hermet::html!(…)`, or a [`PageBody`].
/// - A path with its kind ([`Route`]) says what the `load` receives, so a closure needs no type on its argument. A named
///   function that takes the same context goes there too.
///
/// `M` is inferred.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a path `Page::at` takes",
    label = "not a path, or a path with the kind of page",
    note = "write the path (`\"/about\"`, or `&path` for a `String`), or the path with the kind of page: `shared(\"/about\")`, `bundled(\"/about\")`, `per_member(\"/about\")` or `per_member_bundled(\"/about\")`"
)]
pub trait PageRoute<B, M = ()> {
    type At;
    #[doc(hidden)]
    fn page_at(self, body: B) -> Self::At;
}

impl<T: AsRef<str> + ?Sized, M, B: IntoPageAt<M>> PageRoute<B, M> for &T {
    type At = B::At;
    fn page_at(self, body: B) -> B::At {
        body.into_page_at(Pattern::parse(self.as_ref()))
    }
}

/// A path with the kind of what is at it (#317), as the first argument of [`Page::at`] and of [`Api::get`]. The kind says
/// what the `load` or the handler receives, so a closure needs no type on its argument, and what it may not read does not
/// compile. This is the table for a page; [`Api::get`] has its own, and takes [`shared`] and [`bundled`].
///
/// | Written | The page | `ctx` |
/// |---|---|---|
/// | [`shared`]`("/products")` | the same for everyone | [`context::Page`]: `params()`, `shared()` |
/// | [`bundled`]`("/about")` | the same for everyone, from what is in the Worker alone | [`context::BundledPage`]: `params()` |
/// | [`per_member`]`("/dashboard")` | rendered once per member type | [`context::MemberPage`]: `params()`, `shared()`, `member()` |
/// | [`per_member_bundled`]`("/welcome")` | rendered once per member type, from what is in the Worker alone | [`context::BundledMemberPage`]: `params()`, `member()` |
///
/// ```
/// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
/// # use pages::View;
/// use hermet::{bundled, per_member, shared, Cache, Member, Page};
/// const EDITOR: Member = Member::new("editor");
/// # fn build() {
/// let _ = Page::at(shared("/products/{id}"), |ctx| async move {
///     let _price = ctx.shared().kv_text(hermet::Kv::binding("PRICES"), ctx.params().require("id")?).await?;
///     Ok(View)
/// })
/// .cache(Cache::Ttl(300));
/// let _ = Page::at(bundled("/about/{topic}"), |ctx| async move { Ok(ctx.params().get("topic").map(|_| View)) }).until_deploy();
/// // Who may open the page is said apart from the kind: `.only_for(…)` is written as for a named `load`
/// let _ = Page::at(per_member("/dashboard"), |ctx| async move {
///     let (_member, _shared) = (ctx.member(), ctx.shared());
///     Ok(View)
/// })
/// .only_for([EDITOR])
/// .cache(Cache::Ttl(60));
/// # }
/// ```
///
/// What the kind of page may not do does not compile:
///
/// ```compile_fail,E0599
/// // A bundled page has no shared data
/// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
/// let _ = hermet::Page::at(hermet::bundled("/x"), |ctx| async move { let _ = ctx.shared(); Ok(pages::View) }).until_deploy();
/// ```
///
/// ```compile_fail,E0599
/// // A page that is the same for everyone has no member type
/// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
/// let _ = hermet::Page::at(hermet::shared("/x"), |ctx| async move { let _ = ctx.member(); Ok(pages::View) }).cache(hermet::Cache::None);
/// ```
///
/// ```compile_fail,E0599
/// // A page that reads the shared data cannot be cached until the next deploy
/// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
/// let _ = hermet::Page::at(hermet::shared("/x"), |ctx| async move { let _ = ctx.shared(); Ok(pages::View) }).until_deploy();
/// ```
///
/// ```compile_fail,E0599
/// // A page per member type says who may open it before its cache
/// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
/// let _ = hermet::Page::at(hermet::per_member("/x"), |ctx| async move { let _ = ctx.member(); Ok(pages::View) }).cache(hermet::Cache::None);
/// ```
///
/// ```compile_fail,E0631
/// // A named `load` of another kind
/// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
/// async fn load(_ctx: hermet::context::BundledPage) -> hermet::Result<pages::View> { Ok(pages::View) }
/// let _ = hermet::Page::at(hermet::shared("/x"), load);
/// ```
///
/// `K` and `D` are the kind, and `L` the language type of the site ([`App::routes`]). A site does not write them.
#[must_use]
pub struct Route<'a, K, D, L = NoLocale> {
    path: &'a str,
    _kind: std::marker::PhantomData<fn() -> (K, D, L)>,
}

impl<'a, K, D, L> Route<'a, K, D, L> {
    fn new(path: &'a str) -> Self {
        Route {
            path,
            _kind: std::marker::PhantomData,
        }
    }
}

/// The path of a page that is the same for everyone and reads the shared data: its `load` receives [`context::Page`]
/// (see [`Route`]). For [`Api::get`], of a text or a file that is the same for everyone: its handler receives
/// [`context::SharedApiGet`] (see [`CachedApi`]).
pub fn shared(path: &str) -> Route<'_, Everyone, Live> {
    Route::new(path)
}

/// The path of a page that is the same for everyone, from what is in the Worker alone: its `load` receives
/// [`context::BundledPage`], and the page can be `.until_deploy()` or generated at build time (see [`Route`]). For
/// [`Api::get`], of a text from what is in the Worker alone: its handler receives [`context::BundledApiGet`].
pub fn bundled(path: &str) -> Route<'_, Everyone, Bundled> {
    Route::new(path)
}

/// The path of a page rendered once per member type: its `load` receives [`context::MemberPage`], and
/// `.only_for(…)` says the member types before the cache is chosen (see [`Route`]).
pub fn per_member(path: &str) -> Route<'_, PerMember, Live> {
    Route::new(path)
}

/// The path of a page rendered once per member type, from what is in the Worker alone: its `load` receives
/// [`context::BundledMemberPage`] (see [`Route`]).
pub fn per_member_bundled(path: &str) -> Route<'_, PerMember, Bundled> {
    Route::new(path)
}

/// [`shared`], [`bundled`], [`per_member`] and [`per_member_bundled`] with the site's language type, and the path of a form
/// that reads the language ([`Routes::form`]), from [`App::routes`].
#[derive(Debug, Clone, Copy)]
pub struct Routes<L = NoLocale> {
    _locale: std::marker::PhantomData<L>,
}

impl<L: SiteLocale> Routes<L> {
    /// As [`shared`]: `ctx` is [`context::Page<L>`](context::Page).
    pub fn shared<'a>(&self, path: &'a str) -> Route<'a, Everyone, Live, L> {
        Route::new(path)
    }

    /// As [`bundled`]: `ctx` is [`context::BundledPage<L>`](context::BundledPage).
    pub fn bundled<'a>(&self, path: &'a str) -> Route<'a, Everyone, Bundled, L> {
        Route::new(path)
    }

    /// As [`per_member`]: `ctx` is [`context::MemberPage<L>`](context::MemberPage).
    pub fn per_member<'a>(&self, path: &'a str) -> Route<'a, PerMember, Live, L> {
        Route::new(path)
    }

    /// As [`per_member_bundled`]: `ctx` is [`context::BundledMemberPage<L>`](context::BundledMemberPage).
    pub fn per_member_bundled<'a>(&self, path: &'a str) -> Route<'a, PerMember, Bundled, L> {
        Route::new(path)
    }

    /// The path of a form whose handler reads the language, on a site with languages: `ctx` is
    /// [`context::Form<L>`](context::Form) (see [`Form::at`]). The template writes `{hermet:lang-field}` in the form; a
    /// form sent without it is a 400.
    ///
    /// A site without languages has no such path, and writes the path alone. Its templates cannot write the field: if this
    /// compiled there, the same line would go on compiling after `.locales::<Lang>()` was written above it, and the form
    /// would answer 400 to everyone.
    ///
    /// ```compile_fail,E0277
    /// use hermet::{App, Form, Reject};
    /// fn add(site: App) -> App {
    ///     let routes = site.routes();
    ///     site.form(Form::at(routes.form("/contact"), |_ctx, _form| async { Err(Reject::BadRequest) }))
    /// }
    /// ```
    pub fn form<'a>(&self, path: &'a str) -> FormPath<'a, L>
    where
        L: WithLanguages,
    {
        FormPath {
            path,
            _locale: std::marker::PhantomData,
        }
    }
}

/// The context the `load` of a page receives at a [`Route`].
#[doc(hidden)]
pub trait PageContext {
    type Context;
}
impl<L: SiteLocale> PageContext for Route<'_, Everyone, Live, L> {
    type Context = context::Page<L>;
}
impl<L: SiteLocale> PageContext for Route<'_, Everyone, Bundled, L> {
    type Context = context::BundledPage<L>;
}
impl<L: SiteLocale> PageContext for Route<'_, PerMember, Live, L> {
    type Context = context::MemberPage<L>;
}
impl<L: SiteLocale> PageContext for Route<'_, PerMember, Bundled, L> {
    type Context = context::BundledMemberPage<L>;
}

// `Fn(Context) -> Fut` is a bound of its own beside `IntoPageAt`: it is what gives the compiler the type of a closure's
// argument before it reads the closure's body. `IntoPageAt` alone has an impl per context, and says none
impl<K, D, L, F, Fut, R> PageRoute<F, (Fut, R)> for Route<'_, K, D, L>
where
    Self: PageContext,
    F: Fn(<Self as PageContext>::Context) -> Fut
        + IntoPageAt<((<Self as PageContext>::Context,), R)>,
{
    type At = <F as IntoPageAt<((<Self as PageContext>::Context,), R)>>::At;
    fn page_at(self, load: F) -> Self::At {
        load.into_page_at(Pattern::parse(self.path))
    }
}

/// A page's view on its way into the site's layout (`PageBody::layout(f)` gives it to `f`; prototype, 2026-11-26). Only
/// Hermet makes one, so `into_markup` renders only views whose Server Islands `.layout` has wired.
pub struct PageMain<V>(V);

impl<V: Template> PageMain<V> {
    /// The view, to read what the layout needs from it (the title and so on).
    pub fn view(&self) -> &V {
        &self.0
    }

    /// The rendered view, for the layout's main content (`{main}`). Consumes the `PageMain`. It goes only in a layout
    /// document, outside any Server Island placeholder ([`crate::PageMarkup`]).
    pub fn into_markup(self) -> crate::PageMarkup {
        crate::PageMarkup(Markup::wired(&self.0))
    }
}

/// The part of `PageDocument` that only Hermet can name (a sealed trait): a site cannot implement `PageDocument` for its
/// own type, and cannot call `place`.
mod document {
    use super::{Closed, PageBody, Placed};
    #[diagnostic::on_unimplemented(
        message = "only Hermet implements `PageDocument`: `{Self}` cannot be made a page by hand",
        note = "a page's view is a template made by `hermet::template!`: a whole document goes to `Page::at` as it is, and a fragment is put in the site's layout with `.map(layout)`"
    )]
    pub trait Place: Sized + 'static {
        /// The body as the manifest keeps it: its view rendered, its Server Islands as they were registered.
        fn place<K, D>(body: PageBody<Self, K, D>) -> PageBody<Closed, Placed, Placed>;
    }
}

/// What a `PageBody` passed to `Page::at` may hold as its view: a body already closed in the site's layout ([`Closed`], from
/// `.map(f)`), or a view that is a whole document (`DocumentTemplate`), which `Page::at` renders as it is (2026-11-26).
/// A fragment and rendered `Markup` are neither, and stop at compile time with the message that says to use the layout.
///
/// Only Hermet implements it (2026-11-26): a site's `impl PageDocument for …` does not compile.
#[doc(hidden)]
pub trait PageDocument: document::Place {}
impl<V: document::Place> PageDocument for V {}
impl document::Place for Closed {
    // Already rendered and closed (in the site's layout): kept as it is
    fn place<K, D>(body: PageBody<Closed, K, D>) -> PageBody<Closed, Placed, Placed> {
        PageBody {
            load: body.load,
            per_member: body.per_member,
            islands: body.islands,
            #[cfg(feature = "locales")]
            language: body.language,
            _kind: std::marker::PhantomData,
        }
    }
}
impl<V: Template + DocumentTemplate + 'static> document::Place for V {
    // A whole document: rendered as it is
    fn place<K, D>(body: PageBody<V, K, D>) -> PageBody<Closed, Placed, Placed> {
        let load = body.load;
        let load: LoadFn<Closed> = Box::new(move |shared, params, member| {
            let fut = load(shared, params, member);
            let language = writes_language::<V>();
            Box::pin(async move {
                Ok(fut
                    .await?
                    .map(|view| Closed(page_markup::<V>(language, &view))))
            })
        });
        // The document's own Islands (its template's islands { … })
        PageBody {
            load,
            per_member: body.per_member,
            islands: body.islands,
            #[cfg(feature = "locales")]
            language: body.language,
            _kind: std::marker::PhantomData,
        }
        .wire_from::<V>()
    }
}

impl<V: PageDocument, K, D> PageBody<V, K, D> {
    fn placed(self) -> PageBody<Closed, Placed, Placed> {
        <V as document::Place>::place(self)
    }
}

impl<V: PageDocument, D> IntoPageAt for PageBody<V, Everyone, D> {
    type At = PageAt<D>;
    fn into_page_at(self, pattern: Pattern) -> PageAt<D> {
        PageAt {
            pattern,
            body: self.placed(),
            only_for: None,
            _data: std::marker::PhantomData,
        }
    }
}

impl<V: PageDocument, D> IntoPageAt for PageBody<V, PerMember, D> {
    type At = MemberPageAt<D>;
    fn into_page_at(self, pattern: Pattern) -> MemberPageAt<D> {
        MemberPageAt {
            pattern,
            body: self.placed(),
            _data: std::marker::PhantomData,
        }
    }
}

/// What a `load` passed to `Page::at` may return inside its `Result`: the view, or `Option` of it (`None` is a 404).
/// `R` tells the two apart (`ReturnsView`, `ReturnsOption`).
#[doc(hidden)]
pub trait LoadOutput<R> {
    type View: Template + 'static;
    fn into_view(self) -> Option<Self::View>;
}
#[doc(hidden)]
pub struct ReturnsView;
#[doc(hidden)]
pub struct ReturnsOption;
impl<V: Template + 'static> LoadOutput<ReturnsView> for V {
    type View = V;
    fn into_view(self) -> Option<V> {
        Some(self)
    }
}
impl<V: Template + 'static> LoadOutput<ReturnsOption> for Option<V> {
    type View = V;
    fn into_view(self) -> Option<V> {
        self
    }
}

/// Renders what a directly registered `load` returned. The view's type stays in `PageAt<D, V>`, where choosing the cache
/// asks that it is a whole document.
fn rendered<Fut, O, R>(load: Fut) -> Boxed<Result<Option<Closed>>>
where
    Fut: Future<Output = Result<O>> + 'static,
    O: LoadOutput<R>,
{
    let language = writes_language::<O::View>();
    Box::pin(async move {
        Ok(load
            .await?
            .into_view()
            .map(|view| Closed(page_markup::<O::View>(language, &view))))
    })
}

/// The language of the page whose `load` is being called, for its document `T` when `T` writes it
/// (`{hermet:lang}`, `{hermet:dir}`). Taken when the `load` is called, before its future is awaited: the Shared Renderer sets
/// it around that call only. For a document that writes none, nothing is taken, and no code is left for it.
#[cfg(feature = "locales")]
#[inline(always)]
fn writes_language<T: Template>() -> Option<crate::locale::PageLocale> {
    if T::PAGE_LANGUAGE & hermet_syntax::PAGE_LANGUAGE_PLACEHOLDER != 0 {
        crate::locale::page_locale()
    } else {
        None
    }
}

/// Renders a page's document, with `language` as the value of `{hermet:lang}` and `{hermet:dir}` for a document that
/// writes them; the language before is put back when the rendering ends ([`crate::locale::render_in`]).
#[cfg(feature = "locales")]
#[inline(always)]
fn page_markup<T: Template>(language: Option<crate::locale::PageLocale>, document: &T) -> Markup {
    if T::PAGE_LANGUAGE & hermet_syntax::PAGE_LANGUAGE_PLACEHOLDER != 0 {
        crate::locale::render_in(language, || Markup::wired(document))
    } else {
        Markup::wired(document)
    }
}

/// Without the feature `locales`, a template writes no language of a page (`{hermet:lang}` does not compile), and a
/// page's document is rendered as it is.
#[cfg(not(feature = "locales"))]
#[inline(always)]
fn writes_language<T: Template>() {}

#[cfg(not(feature = "locales"))]
#[inline(always)]
fn page_markup<T: Template>((): (), document: &T) -> Markup {
    Markup::wired(document)
}

/// A `load` function as a page: one impl per context, and one for a `load` without arguments. `$data` says whether the
/// context has `Shared` (`Live`) or not (`Bundled`); a context with `member()` is a page per member type. The closure
/// calls `load` with what it takes.
macro_rules! direct_load {
    (everyone, $data:ty, [$($g:tt)*], $locale:ty, ($($arg:ty),*), |$load:ident, $shared:ident, $params:ident| $call:expr) => {
        impl<F, Fut, O, R, $($g)*> IntoPageAt<(($($arg,)*), R)> for F
        where
            F: Fn($($arg),*) -> Fut + 'static,
            Fut: LoadFuture<Output = Result<O>> + 'static,
            O: LoadOutput<R>,
        {
            type At = PageAt<$data, <O as LoadOutput<R>>::View, DirectLoad<F, (($($arg,)*), R)>>;
            fn into_page_at(self, pattern: Pattern) -> Self::At {
                PageAt { pattern, body: DirectLoad { load: self, _shape: std::marker::PhantomData }, only_for: None, _data: std::marker::PhantomData }
            }
        }
        impl<F, Fut, O, R, $($g)*> PageContents for DirectLoad<F, (($($arg,)*), R)>
        where
            F: Fn($($arg),*) -> Fut + 'static,
            Fut: LoadFuture<Output = Result<O>> + 'static,
            O: LoadOutput<R>,
        {
            type Locale = $locale;
            fn into_body(self) -> PageBody<Closed, Placed, Placed> {
                let $load = self.load;
                let load: LoadFn<Closed> = Box::new(move |$shared, $params, _member| rendered($call.into_load_future()));
                PageBody::from_load(load, false).wire_from::<<O as LoadOutput<R>>::View>()
            }
            fn into_unused_body(self) -> PageBody<Closed, Placed, Placed> {
                // Never called: the Gate answers 404 for such a page before the Shared Renderer. An error, not a 404 of its
                // own, so that a later change that does call it is seen
                let load: LoadFn<Closed> = Box::new(|_shared, _params, _member| {
                    Box::pin(async { Err(Error::RustError("this page is generated at build time: its load is not in the Worker".into())) })
                });
                PageBody::from_load(load, false).wire_from::<<O as LoadOutput<R>>::View>()
            }
            const BUILD_TIME: bool = Fut::BUILD_TIME;
        }
        impl<F, Fut, O, R, $($g)*> ViewLoad for DirectLoad<F, (($($arg,)*), R)>
        where
            F: Fn($($arg),*) -> Fut + 'static,
            Fut: LoadFuture<Output = Result<O>> + 'static,
            O: LoadOutput<R>,
        {
            type View = <O as LoadOutput<R>>::View;
            type Locale = $locale;
            const BUILD_TIME: bool = Fut::BUILD_TIME;
            fn into_view_load(self) -> LoadFn<Self::View> {
                let $load = self.load;
                Box::new(move |$shared, $params, _member| {
                    let fut = $call.into_load_future();
                    Box::pin(async move { Ok(fut.await?.into_view()) })
                })
            }
        }
    };
    (per_member, $data:ty, [$($g:tt)*], $locale:ty, ($($arg:ty),*), |$load:ident, $shared:ident, $params:ident, $member:ident| $call:expr) => {
        impl<F, Fut, O, R, $($g)*> IntoPageAt<(($($arg,)*), R)> for F
        where
            F: Fn($($arg),*) -> Fut + 'static,
            Fut: Future<Output = Result<O>> + 'static,
            O: LoadOutput<R>,
        {
            type At = MemberPageAt<$data, <O as LoadOutput<R>>::View, DirectLoad<F, (($($arg,)*), R)>>;
            fn into_page_at(self, pattern: Pattern) -> Self::At {
                MemberPageAt { pattern, body: DirectLoad { load: self, _shape: std::marker::PhantomData }, _data: std::marker::PhantomData }
            }
        }
        impl<F, Fut, O, R, $($g)*> PageContents for DirectLoad<F, (($($arg,)*), R)>
        where
            F: Fn($($arg),*) -> Fut + 'static,
            Fut: Future<Output = Result<O>> + 'static,
            O: LoadOutput<R>,
        {
            type Locale = $locale;
            fn into_body(self) -> PageBody<Closed, Placed, Placed> {
                let $load = self.load;
                let load: LoadFn<Closed> = Box::new(move |$shared, $params, member| match member {
                    Some($member) => rendered($call),
                    None => member_missing(),
                });
                PageBody::from_load(load, true).wire_from::<<O as LoadOutput<R>>::View>()
            }
        }
        impl<F, Fut, O, R, $($g)*> ViewLoad for DirectLoad<F, (($($arg,)*), R)>
        where
            F: Fn($($arg),*) -> Fut + 'static,
            Fut: Future<Output = Result<O>> + 'static,
            O: LoadOutput<R>,
        {
            type View = <O as LoadOutput<R>>::View;
            type Locale = $locale;
            const PER_MEMBER: bool = true;
            fn into_view_load(self) -> LoadFn<Self::View> {
                let $load = self.load;
                Box::new(move |$shared, $params, member| match member {
                    Some($member) => {
                        let fut = $call;
                        Box::pin(async move { Ok(fut.await?.into_view()) })
                    }
                    None => member_missing(),
                })
            }
        }
    };
}
// A page that needs nothing: no argument
direct_load!(
    everyone,
    Bundled,
    [],
    NoLocale,
    (),
    |load, _shared, _params| load()
);
// One context value (#317): four kinds of page, each with what it may read. `Lc` is the site's language type,
// or `NoLocale`; the context takes the page's language when the `load` is called (`SiteLocale::here`), which is when the
// Shared Renderer has set it (`crate::locale::with_page`)
direct_load!(everyone, Bundled, [Lc: SiteLocale], Lc, (context::BundledPage<Lc>), |load, _shared, params| load(context::BundledPage { params, here: Lc::here() }));
direct_load!(everyone, Live, [Lc: SiteLocale], Lc, (context::Page<Lc>), |load, shared, params| load(context::Page { params, shared, here: Lc::here() }));
direct_load!(per_member, Bundled, [Lc: SiteLocale], Lc, (context::BundledMemberPage<Lc>), |load, _shared, params, member| load(context::BundledMemberPage { params, member, here: Lc::here() }));
direct_load!(per_member, Live, [Lc: SiteLocale], Lc, (context::MemberPage<Lc>), |load, shared, params, member| load(context::MemberPage { params, shared, member, here: Lc::here() }));

impl<D, V, L> PageAt<D, V, L>
where
    V: Template + 'static,
    L: ViewLoad<View = V>,
{
    /// Puts the page in the site's layout `f`: `Page::at("/about", about::load).layout(layout).until_deploy()`. `f`
    /// receives the view that `load` returns as a [`PageMain`] and returns the layout's document, as for
    /// [`PageBody::layout`]; the view's Server Islands and the layout's are both wired, and a placeholder name in both
    /// stops the build.
    ///
    /// The cache is chosen after it, as for any page: `.cache(…)`, `.until_deploy()`, `.prerender()` or
    /// `.prerender_each(paths)`. With the last two, the Worker carries neither `load` nor `f`, nor the templates only
    /// they use: both are still the functions themselves here, not behind a pointer ([`PageContents`]). A layout that
    /// a page rendered on request also uses stays in the Worker for that page. A page in a layout written as a
    /// `PageBody` (`PageBody::bundled(load).layout(f)`) and generated at build time is kept in the Worker, and the
    /// render program says so.
    ///
    /// For a page given as a `load` function, the same for everyone or per member type (`.layout(f)` comes before or
    /// after `.only_for(…)`; see [`MemberPageAt::layout`]).
    pub fn layout<U, M>(self, f: M) -> PageAt<D, U, LaidOut<L, M, U>>
    where
        U: Template + DocumentTemplate,
        M: Fn(PageMain<V>) -> U + 'static,
    {
        const {
            assert!(
                crate::shared_placeholder_name(V::PLACEHOLDER_NAMES, U::PLACEHOLDER_NAMES).is_none(),
                "the page's template and its layout have a Server Island placeholder (data-island) with the same name: one name is one placeholder and one Island"
            )
        };
        PageAt {
            pattern: self.pattern,
            body: LaidOut {
                inner: self.body,
                layout: f,
                _document: std::marker::PhantomData,
            },
            only_for: self.only_for,
            _data: std::marker::PhantomData,
        }
    }
}

impl<D, V, L: PageContents> PageAt<D, V, L> {
    fn with(self, cache: CachePolicy) -> Page<L::Locale> {
        Page {
            limits: Vec::new(),
            pattern: self.pattern,
            body: self.body.into_body(),
            cache,
            not_found_ttl: 60,
            tags: |_| Vec::new(),
            only_for: self.only_for,
            access: None,
            redirect: None,
            build_time: L::BUILD_TIME,
            prerender: None,
            canonical: None,
            kept: None,
            #[cfg(not(target_arch = "wasm32"))]
            generated_kept: false,
            #[cfg(feature = "locales")]
            langs: PageLangs::EVERY,
            _locale: std::marker::PhantomData,
        }
    }

    /// Chooses how long to keep the page in Workers Cache (Q4 of the tree in plan chapter 4).
    pub fn cache(self, cache: Cache) -> Page<L::Locale>
    where
        V: DocumentTemplate,
    {
        self.with(CachePolicy::Chosen(cache))
    }
}

impl<V, L: PageContents> PageAt<Bundled, V, L> {
    /// Declares that the page is turned into HTML at build time and served from Static Assets (plan 5.8, 6.1): one page,
    /// at the path given to `Page::at`. For a path with a `{param}`, which is many pages, see [`Self::prerender_each`].
    ///
    /// `/about` is written as `about.html`, and `/` as `index.html`. To serve the page as a folder (`/about/`, written
    /// as `about/index.html`), name that URL with `.prerender_each(paths)`: a path given to `Page::at` cannot end with `/`.
    ///
    /// The manifest is the one place that says which pages are generated. Static generation (`hermet build` /
    /// `hermet deploy`) builds the Worker, then runs the site's render program natively (no Worker is started), which is
    /// one line after the site is brought in: `hermet::render_main!(manifest::app);`. It walks the manifest and, for each URL of each page
    /// declared here, calls this page's own `load` with that URL's route values and writes the result
    /// ([`App::write_prerendered`]). `hermet build` then checks the finished HTML and `_headers`, and writes them to
    /// `.hermet/public`. (Until 2026-11-30 the render program repeated the list by hand and rendered a view of its own;
    /// nothing checked the two against each other.)
    ///
    /// Only a page whose `load` does not take `Shared` can be generated (as for `.until_deploy()`): the program runs on
    /// the build machine, where there is no D1 or KV to read, so the page can use only what is deployed with the code. A
    /// `load` that waits for anything (a request, a timer) stops the generation.
    ///
    /// In production, Static Assets returns the finished HTML. When a request matching this page's path reaches the Gate (a
    /// URL that was not generated, etc.), it returns 404 without calling Load. There is no fallback to dynamic rendering.
    /// The Worker therefore does not carry the page: a `load` function given to `Page::at` is compiled into the render
    /// program only, with the templates only it uses ([`PageContents::into_unused_body`]).
    ///
    /// A page with Server Islands, `only_for`, or `redirect_with` stops at startup when passed to the manifest
    /// (in production neither the Gate nor the Shared Renderer runs, so nothing that runs per request can be attached). So does
    /// a page whose path has a `{param}`: it needs the list of `.prerender_each(paths)`.
    ///
    /// Until 0.8.0 this method took the list (`.prerender(paths)`); that is `.prerender_each(paths)` now.
    #[inline(always)]
    pub fn prerender(self) -> Page<L::Locale>
    where
        V: DocumentTemplate,
    {
        self.generated(Prerender::ThisPath)
    }

    /// Declares that the page is turned into HTML at build time, once for each URL that `paths` returns. Each URL must
    /// match the page's path: `/notes/{slug}` with `/notes/a` and `/notes/b`. A URL that ends with `/` is written as a
    /// folder (`/notes/a/` as `notes/a/index.html`), any other as a file (`/notes/a` as `notes/a.html`).
    ///
    /// Everything else is as for [`Self::prerender`], which is the short form for a path without a `{param}`. Such a
    /// path can use this method too, to name its URL itself (`/about/`).
    // Inlined, so that in the Worker the caller's `paths` is an unused value there and not an argument of a call
    #[inline(always)]
    pub fn prerender_each(self, paths: PrerenderFn) -> Page<L::Locale>
    where
        V: DocumentTemplate,
    {
        // The render program runs natively: it calls `paths`, and `load` for each URL. The Worker (wasm32) calls
        // neither, and keeps neither: a list of URLs often names what the pages are made of (the website's list of
        // chapters holds each chapter's template), so a Worker that kept the list would carry the pages with it
        #[cfg(target_arch = "wasm32")]
        let paths: PrerenderFn = {
            let _ = paths;
            Vec::new
        };
        self.generated(Prerender::Each(paths))
    }

    /// As [`Self::prerender_each`], with the date each page last changed: `paths` returns [`crate::PrerenderUrl`]s, and a
    /// date given with `.modified(date)` is written to `sitemap.xml` as that URL's `<lastmod>`. A URL without a date
    /// is listed without `<lastmod>`, as every URL of `.prerender()` and `.prerender_each(paths)` is.
    ///
    /// The date is the site's statement of when the page's content changed. Hermet does not work one out: not from
    /// the build, the deploy or a file's time. A date that is not a date (`2026-12-01`) or a date and time with its
    /// seconds and its time zone (`2026-12-01T09:30:00+09:00`) stops the build. A page left out of the sitemap (`Page::canonical`,
    /// `App::own_sitemap()`, no public origin) has no use for its date, and the date is still checked.
    ///
    /// For a page without a `{param}` that has a date, use this method with its one URL.
    // Inlined for the same reason as prerender_each: in the Worker the caller's `paths` is an unused value
    #[inline(always)]
    pub fn prerender_each_dated(self, paths: PrerenderDatedFn) -> Page<L::Locale>
    where
        V: DocumentTemplate,
    {
        #[cfg(target_arch = "wasm32")]
        let prerender = {
            let _ = paths;
            Prerender::Each(Vec::new)
        };
        #[cfg(not(target_arch = "wasm32"))]
        let prerender = Prerender::EachDated(paths);
        self.generated(prerender)
    }

    /// The page as one generated at build time. In the Worker (wasm32) its `load` is not kept
    /// ([`PageContents::into_unused_body`]).
    #[inline(always)]
    fn generated(self, prerender: Prerender) -> Page<L::Locale> {
        #[cfg(not(target_arch = "wasm32"))]
        let body = self.body.into_body();
        #[cfg(target_arch = "wasm32")]
        let body = self.body.into_unused_body();
        Page {
            limits: Vec::new(),
            pattern: self.pattern,
            body,
            cache: CachePolicy::Chosen(Cache::None),
            not_found_ttl: 60,
            tags: |_| Vec::new(),
            only_for: self.only_for,
            access: None,
            redirect: None,
            build_time: L::BUILD_TIME,
            prerender: Some(prerender),
            canonical: None,
            kept: None,
            #[cfg(not(target_arch = "wasm32"))]
            generated_kept: L::KEPT_WHEN_GENERATED,
            #[cfg(feature = "locales")]
            langs: PageLangs::EVERY,
            _locale: std::marker::PhantomData,
        }
    }

    /// Shared until the next deploy (Q3 of the tree in plan chapter 4, chapter 6). Only pages whose Load does not receive `Shared` can choose this.
    ///
    /// The cache is per data center, so Load runs at different times in each data center.
    /// If it could read data outside the deploy (D1, KV, etc.), each data center would keep different contents until the next deploy.
    /// So `Shared` is not passed (D18). Reading the time or random numbers cannot be stopped by types; that is left to convention.
    pub fn until_deploy(self) -> Page<L::Locale>
    where
        V: DocumentTemplate,
    {
        self.with(CachePolicy::UntilDeploy)
    }
}

impl Page {
    /// The page at `route`: a path, or a path with the kind of page ([`Route`]). Its contents are a `PageBody` the page's
    /// file defines (Load and Islands), or the page's `load` function itself (see [`IntoPageAt`]).
    ///
    /// - A named `load` goes with the path alone, and its argument says the kind of page:
    ///   `Page::at("/products", products::load)`.
    /// - A closure goes with the kind on the path, and needs no types: `Page::at(shared("/products"), |ctx| async move { … })`.
    ///
    /// A page whose HTML takes no value needs neither: `Page::at("/about", hermet::html!("pages/about.html"))` names the
    /// HTML file, and the macro gives the `load` ([`crate::html!`]).
    pub fn at<M, B, R: PageRoute<B, M>>(route: R, body: B) -> R::At {
        route.page_at(body)
    }
}

impl<Lc> Page<Lc> {
    /// Limit requests at the Gate, before rendering or starting Server Islands.
    /// GET and HEAD for the registered pattern share a count, including cache hits.
    /// Static Assets serve prerendered pages outside the Gate.
    pub fn limit(mut self, limit: crate::Limit) -> Self {
        assert!(self.prerender.is_none(), "Page::limit: {} is prerendered and served by Static Assets, so it cannot have a request limit", self.pattern.source());
        self.limits.push(limit);
        self
    }

    /// Without the feature `locales`: does not compile, and says how to turn the feature on.
    #[cfg(not(feature = "locales"))]
    #[doc(hidden)]
    pub fn only_in<L: Locale, const N: usize>(self, _langs: [L; N]) -> Self
    where
        L: crate::locale::LocalesFeature,
    {
        self
    }

    /// Without the feature `locales`: does not compile, and says how to turn the feature on.
    #[cfg(not(feature = "locales"))]
    #[doc(hidden)]
    pub fn unlocalized(self) -> Self
    where
        Lc: crate::locale::LocalesFeature,
    {
        self
    }

    /// Makes the page one page on a site with languages: it is at its path as written (`/status`), in the site's
    /// default language, and at no language's path (`/ja/status` is a 404; with a prefix on every language,
    /// `/en/status` too). For a page that is not read in a language: a status page, a page a program reads. It is
    /// cached once, at its path.
    ///
    /// Its `load` may read the language (`context::Page<Lang>`): it receives the site's default language, and
    /// `ctx.url()` is the path itself. `{hermet:lang}` writes the default language too. A `load` that reads another
    /// language type than the site's still does not compile, nor does a page marked so on a site without languages,
    /// nor one given `.only_in(…)` as well, in either order.
    #[cfg(feature = "locales")]
    pub fn unlocalized(self) -> Page<Unlocalized<Lc>>
    where
        Lc: crate::locale::TakesUnlocalized,
    {
        Page {
            langs: PageLangs::UNLOCALIZED,
            ..self
        }
        .retyped()
    }

    /// The same page, under another language type. `App::page` keeps every page as `Page<NoLocale>`: the language type
    /// is checked when the page is added, and what is left of it is `langs`.
    fn retyped<To>(self) -> Page<To> {
        Page {
            limits: self.limits,
            pattern: self.pattern,
            body: self.body,
            cache: self.cache,
            not_found_ttl: self.not_found_ttl,
            tags: self.tags,
            only_for: self.only_for,
            access: self.access,
            redirect: self.redirect,
            prerender: self.prerender,
            canonical: self.canonical,
            kept: self.kept,
            build_time: self.build_time,
            #[cfg(not(target_arch = "wasm32"))]
            generated_kept: self.generated_kept,
            #[cfg(feature = "locales")]
            langs: self.langs,
            _locale: std::marker::PhantomData,
        }
    }

    /// The languages the page is in, on a site with languages: `Page::at("/campaign", campaign::load).until_deploy().only_in([Lang::Ja])`.
    /// Without it, a page is in every language of the site.
    ///
    /// The path of another language is a 404, and the page's `load` is not called for it. With a prefix on every
    /// language, the path without a language (`/campaign`) redirects to one of the page's own languages. A translation
    /// that exists for some values of a path and not for others is not this: its `load` returns `None` (a 404).
    ///
    /// An empty list, and a page marked `.unlocalized()`, do not compile. Given twice, the second list is the page's.
    #[cfg(feature = "locales")]
    pub fn only_in<L: Locale, const N: usize>(self, langs: [L; N]) -> Page<crate::OnlyIn<L>>
    where
        L: crate::locale::LangsFor<Lc>,
    {
        const {
            assert!(N > 0, ".only_in([]) names no language: a page in no language is no page. Remove the page, or name its languages")
        };
        let mut mask = 0_u64;
        for lang in langs {
            let index = L::ALL
                .iter()
                .position(|l| *l == lang)
                .expect("a language of .only_in(…) is one of Locale::ALL");
            assert!(index < 64, "a site has at most 64 languages");
            mask |= 1 << index;
        }
        Page {
            langs: PageLangs::only(mask),
            ..self
        }
        .retyped()
    }

    /// The member types allowed into this page (plan 7.3). The Gate checks before calling the Shared Renderer.
    /// If not logged in, 302 to the login page (401 if there is no `App::guest_redirect`). If the member type is not allowed, 403.
    /// If omitted, the page is served to everyone.
    pub fn only_for(mut self, members: impl IntoIterator<Item = Member>) -> Self {
        self.only_for = Some(members.into_iter().collect());
        self
    }

    /// The page is for the people an application of Cloudflare Access lets in: anyone else gets 403, before the page is
    /// asked of the Shared Renderer.
    ///
    /// ```
    /// use hermet::{AccessApp, Cache, Page};
    /// const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
    /// # fn page(orders: hermet::Page) -> hermet::Page {
    /// // Page::at("/staff/orders", orders::load).cache(Cache::Ttl(60))
    /// orders.cloudflare_access(STAFF)
    /// # }
    /// ```
    ///
    /// - **The HTML is one for everyone let in**, and it is cached: the page's `load` is not told who asks. What is about the
    ///   person comes from a Server Island of the page ([`context::ServerIsland::identity`]), or from an API at
    ///   [`cloudflare_access`]
    /// - It says nothing of [`Member`]. A page with `.only_for(…)` as well needs both
    /// - A page generated at build time (`.prerender()`) cannot have it, and neither can one with `.keep_across_deploys(…)`:
    ///   the manifest stops. Static Assets serves a generated page without calling the Gate
    /// - The check is for this page. Files in `public/`, and the scripts and styles under `/assets/`, are served before the
    ///   Gate: to close a whole site, protect the Worker itself with an Access application
    pub fn cloudflare_access(mut self, app: crate::AccessApp) -> Self {
        self.access = Some(AccessGuard::new(app));
        self
    }

    /// The page's Cache-Tag. `Purge::Tag` purges them together. Hermet always adds the `path:<path>` tag.
    pub fn tags(mut self, tags: fn(&RouteParams) -> Vec<String>) -> Self {
        self.tags = tags;
        self
    }

    pub fn not_found_ttl(mut self, seconds: u32) -> Self {
        self.not_found_ttl = seconds;
        self
    }

    /// Redirects based on user settings, before the cache (plan 5.7, D30). The Gate calls `f` after the `only_for` check and before calling the Shared Renderer.
    ///
    /// `f` receives only the session and the path values, not `Deps`. Keep settings in the session (D28).
    /// It can return only `Go::Stay` or `Go::to(path)` (a 302 to the same site). If the destination page also has `redirect_with`,
    /// the Gate follows it right there and redirects once to the final destination. Loops (back to a path already visited, more than 4 hops)
    /// and invalid destinations are logged and not redirected.
    pub fn redirect_with(mut self, f: RedirectFn) -> Self {
        self.redirect = Some(f);
        self
    }

    /// Names the page's canonical URL, in place of the one Hermet writes.
    ///
    /// When the site declares its public origin (`Config::public_origin` in cloudflare.rs), every page gets
    /// `<link rel="canonical" href="<origin><path>">` in its `<head>`: the page's own address, without the query string
    /// (a page does not receive it, so the query does not change the page). A page with `only_for` or
    /// `cloudflare_access` gets none. This
    /// changes that for one page:
    /// - `Some(Url::local("/notes/hello"))`: another page of this site (two routes with the same content). Written with the origin;
    /// - `Some(Url::https("https://first.example/post"))`: another site (content first published there);
    /// - `None`: no canonical URL (a page that is not meant to be found by search).
    ///
    /// A page whose canonical URL is not its own address is left out of the `sitemap.xml` static generation writes.
    /// Without a public origin nothing is written, whatever `f` returns.
    pub fn canonical(mut self, f: CanonicalFn) -> Self {
        self.canonical = Some(f);
        self
    }

    /// Keeps the page's cached HTML across deploys, until the seconds of its `Cache::Ttl` have passed:
    /// `Page::at("/articles/{id}", article::load).cache(Cache::Ttl(86_400)).keep_across_deploys(1)`.
    ///
    /// Without it, every deploy starts from an empty cache, and each page is rendered again at its first request in each
    /// data center. With it, an entry made before a deploy is still used after it, when all of these hold:
    /// - **the build is the same in what the HTML depends on**: the files the site serves (the ones it names in `assets/`, `public/`, the JS
    ///   and CSS in `/assets/`), its Content-Security-Policy, its templates, its public origin and the version of Hermet
    ///   (its release number, not a commit: two commits of Hermet under one number are the same here).
    ///   Hermet compares them (one value for the site, [`crate::Generated::html_key`]); a deploy that changes any of them
    ///   renders the page again;
    /// - **`version` is the same**. It is the site's to raise, when the older HTML must not be shown any longer although
    ///   nothing above changed: the Rust that renders the page changed, the data it reads comes from another place, a
    ///   dependency changed what it writes, the page's tags or its canonical URL changed. A deploy that leaves the page's
    ///   HTML as it was (a form's handler, an API) leaves `version` as it is;
    /// - **the seconds are the same** (`Cache::Ttl`, and `not_found_ttl`): after a deploy that changes them, entries
    ///   made under the older ones are not used;
    /// - the seconds have not passed, and nothing purged the entry. `Purge` removes an entry whichever deploy made it.
    ///
    /// It does not make the page live longer: the seconds count from the time the page was rendered, and a deploy
    /// neither extends nor shortens them. What it removes is the deploy as a second reason for an entry to end. So the
    /// seconds are how old a page may be shown, as before, and entries end at different times per page and per data center.
    ///
    /// For a public page that is cached with `.cache(Cache::Ttl(seconds))`. On any other page (with `only_for`,
    /// `.until_deploy()`, `Cache::None`, generated at build time) the manifest stops at startup and says why. A page's
    /// `load` and its templates run in the new build only when the page is rendered again, so what must change at the
    /// deploy is not for a kept page.
    ///
    /// **A page with Server Islands** (in the page or in its layout) can be kept. What is kept is the shared HTML,
    /// with the Islands' placeholders in it. The Islands are never kept: they run at each request, in the build that
    /// answers, with the visitor's session, so a change to an Island shows at the deploy. One more condition holds for
    /// such a page: **its placeholders have the names the build fills**. A deploy after which the names of the page's
    /// Server Islands differ (an Island added, removed or renamed, a layout whose Islands have other names) renders it
    /// again, without `version` being raised. Only the names are compared: a page moved to another layout that the
    /// site already had, with Islands of the same names, keeps its entry, so raise `version` for it, as for any change
    /// to the Rust that renders the page. What a placeholder shows when its Island returns `Ok(None)` is part of the
    /// shared HTML, and is kept with it.
    pub fn keep_across_deploys(mut self, version: u32) -> Self {
        self.kept = Some(version);
        self
    }

    /// What this page is cached under when it is kept across deploys ([`crate::cache::kept_key`]); `None` for a page
    /// whose cache ends at the deploy. The Gate and the Shared Renderer both ask here, so they name the same entry.
    ///
    /// On a site with languages, `html_key` holds what the declaration of the languages decides of a page's HTML and
    /// URL too (`AppCore::html_key`).
    fn kept_key(&self, html_key: &str) -> Option<String> {
        match (self.kept, self.cache) {
            // Without the build's value there is nothing to tell two builds apart by: the page ends at the deploy
            (Some(version), CachePolicy::Chosen(Cache::Ttl(ttl))) if !html_key.is_empty() => {
                // The Server Islands the page wires: the Shared Renderer compares them with the HTML before it returns it
                // (check_rendered_html), so they are the placeholders in what the cache holds
                let placeholders: Vec<&str> =
                    self.body.islands.iter().map(|island| island.name).collect();
                Some(crate::cache::kept_key(
                    html_key,
                    version,
                    ttl,
                    self.not_found_ttl,
                    &placeholders,
                ))
            }
            _ => None,
        }
    }

    /// The URL to write as this page's `rel="canonical"` when it is served at `path` (`None`: write none).
    /// `origin` is the site's public origin, if it declares one.
    fn canonical_url(
        &self,
        origin: Option<&str>,
        path: &str,
        params: &RouteParams,
    ) -> Option<String> {
        let origin = origin?;
        match self.canonical {
            // A fragment (`Url::fragment`) names no page: nothing is written for it
            Some(named) => named(params)
                .filter(|url| !url.as_str().starts_with('#'))
                .map(|url| {
                    if url.as_str().starts_with('/') {
                        format!("{origin}{}", url.as_str())
                    } else {
                        url.as_str().to_string()
                    }
                }),
            // A page that is not for everyone is not a page for search: nothing names it
            None if self.only_for.is_some() || self.access.is_some() => None,
            None => Some(format!("{origin}{path}")),
        }
    }
}

type TextFn = Box<dyn Fn(Shared, RouteParams) -> Boxed<Result<Option<Text>>>>;
type PublicFileFn = Box<dyn Fn(Shared, RouteParams) -> Boxed<Result<Option<File>>>>;

/// What [`Api::get`] takes first: the path alone (JSON, never cached), or the path with who gets the answer:
/// [`shared`] and [`bundled`] (everyone, cached), [`logged_in`], [`only_for`] and [`cloudflare_access`] (per user, never
/// cached).
///
/// `M` is inferred.
#[diagnostic::on_unimplemented(
    message = "`Api::get` cannot take this route with this handler",
    label = "not a route `Api::get` takes",
    note = "write the path (`\"/api/favorites\"`: JSON, never cached), `shared(\"/feed.xml\")` or `bundled(\"/robots.txt\")` (the same for everyone, cached), `logged_in(\"/receipt.pdf\")`, `only_for([EDITOR], \"/report.csv\")` or `cloudflare_access(STAFF, \"/orders.csv\")` (per user, never cached)",
    note = "`per_member(…)` and `per_member_bundled(…)` are for pages, and so are the kinds of `App::routes()`: a feed or a file has no language"
)]
pub trait ApiRoute<F, M = ()> {
    type At;
    #[doc(hidden)]
    fn get_at(self, handle: F) -> Self::At;
}

impl<T: AsRef<str> + ?Sized, F, Fut, V> ApiRoute<F, (Fut, V)> for &T
where
    F: Fn(context::ApiGet) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<V, Reject>> + 'static,
    V: JsonValue + 'static,
{
    type At = Api;
    fn get_at(self, handle: F) -> Api {
        let handle: ReadFn = Box::new(move |deps, session, query| {
            let fut = handle(context::ApiGet::new(deps, session, query));
            Box::pin(async move { json_reply(true, serde_json::to_string(&fut.await?), &[]) })
        });
        Api {
            pattern: fixed_write_path(self.as_ref()),
            handle: ApiHandle::Get(handle),
            limits: Vec::new(),
        }
    }
}

/// The context the handler of a GET API receives at a [`Route`] for everyone.
#[doc(hidden)]
pub trait ApiContext {
    type Context;
    fn context(shared: Shared, params: RouteParams) -> Self::Context;
}
impl ApiContext for Route<'_, Everyone, Live> {
    type Context = context::SharedApiGet;
    fn context(shared: Shared, params: RouteParams) -> context::SharedApiGet {
        context::SharedApiGet { params, shared }
    }
}
impl ApiContext for Route<'_, Everyone, Bundled> {
    type Context = context::BundledApiGet;
    fn context(_shared: Shared, params: RouteParams) -> context::BundledApiGet {
        context::BundledApiGet { params }
    }
}

// As for a page (`PageRoute`), `Fn(Context) -> Fut` is a bound of its own: it is what gives the compiler the type of a
// closure's argument before it reads the closure's body
impl<'a, D: 'static, F, Fut, R> ApiRoute<F, (Fut, R)> for Route<'a, Everyone, D>
where
    Route<'a, Everyone, D>: ApiContext,
    F: Fn(<Self as ApiContext>::Context) -> Fut + 'static,
    Fut: Future<Output = Result<R>> + 'static,
    R: CachedReply<D>,
{
    type At = CachedApiAt<D>;
    fn get_at(self, handle: F) -> CachedApiAt<D> {
        let load =
            R::load(move |shared, params| handle(<Self as ApiContext>::context(shared, params)));
        CachedApiAt {
            pattern: Pattern::parse(self.path),
            load,
            _data: std::marker::PhantomData,
        }
    }
}

#[doc(hidden)]
pub enum CachedLoad {
    Text(TextFn),
    File(PublicFileFn),
}

/// What the handler of a GET API at [`shared`] or [`bundled`] returns: [`Text`], or at [`shared`] a [`File`], or `Option`
/// of it (`None` is a 404).
///
/// A value is not sent as JSON here, as it is at a path alone: a `String` meant for `robots.txt` would go out as a JSON
/// string. Public JSON is `Text::json(&value)?`. Nor is [`Json`] taken: it can carry a cookie, and the answer is cached.
#[diagnostic::on_unimplemented(
    message = "a handler at this route cannot return `{Self}`",
    label = "not an answer this route can cache",
    note = "return `Text` (`Text::xml(…)`, `Text::json(&value)?`, …) or, at `shared(…)`, `File` (`File::r2(…)`, `File::bytes(…)`); `Option` of it answers 404 for `None`",
    note = "a `File` lives outside the deploy, so `bundled(…)` does not take it"
)]
pub trait CachedReply<D>: Sized {
    #[doc(hidden)]
    fn load<
        F: Fn(Shared, RouteParams) -> Fut + 'static,
        Fut: Future<Output = Result<Self>> + 'static,
    >(
        f: F,
    ) -> CachedLoad;
}
impl<D> CachedReply<D> for Option<Text> {
    fn load<
        F: Fn(Shared, RouteParams) -> Fut + 'static,
        Fut: Future<Output = Result<Self>> + 'static,
    >(
        f: F,
    ) -> CachedLoad {
        CachedLoad::Text(Box::new(move |shared, params| Box::pin(f(shared, params))))
    }
}
impl<D> CachedReply<D> for Text {
    fn load<
        F: Fn(Shared, RouteParams) -> Fut + 'static,
        Fut: Future<Output = Result<Self>> + 'static,
    >(
        f: F,
    ) -> CachedLoad {
        CachedLoad::Text(Box::new(move |shared, params| {
            let fut = f(shared, params);
            Box::pin(async move { fut.await.map(Some) })
        }))
    }
}
impl CachedReply<Live> for Option<File> {
    fn load<
        F: Fn(Shared, RouteParams) -> Fut + 'static,
        Fut: Future<Output = Result<Self>> + 'static,
    >(
        f: F,
    ) -> CachedLoad {
        CachedLoad::File(Box::new(move |shared, params| Box::pin(f(shared, params))))
    }
}
impl CachedReply<Live> for File {
    fn load<
        F: Fn(Shared, RouteParams) -> Fut + 'static,
        Fut: Future<Output = Result<Self>> + 'static,
    >(
        f: F,
    ) -> CachedLoad {
        CachedLoad::File(Box::new(move |shared, params| {
            let fut = f(shared, params);
            Box::pin(async move { fut.await.map(Some) })
        }))
    }
}

/// Text or a file that is the same for everyone, kept in Workers Cache: what [`Api::get`] makes at [`shared`] or
/// [`bundled`], once its cache is chosen (`robots.txt`, `sitemap.xml`, RSS, public JSON, audio).
///
/// - As with pages, the Gate calls the Shared Renderer, and the Shared Renderer's response is stored in Workers Cache. The handler
///   receives only the path values and, at [`shared`], the shared data (not the session, a cookie, the query or a header), so
///   there is no way for per-user values to mix in. The query is ignored
/// - Any site may ask, a crawler or a feed reader included. A page of another site cannot read a text (no CORS headers)
/// - Hermet adds the headers, `Content-Security-Policy: default-src 'none'; sandbox` and `nosniff` among them. The type is
///   one of the allow lists ([`TextKind`](crate::TextKind), [`FileKind`])
/// - A [`Text`] goes to the browser with `Cache-Control: no-cache` (caching happens on the Shared Renderer side)
///
/// A [`File`]:
///
/// - **The cache handles Range**: the Gate passes Range to the Shared Renderer, and the cache returns 206 and `Content-Range` from the stored whole
///   (416 when out of range) (confirmed 2026-11-20 on Cloudflare). Multiple ranges and a Range with `If-Range`
///   are dropped by the Gate, which returns the whole file with 200. When the whole file arrives without going through the cache (local wrangler dev, etc.), the Gate slices it
/// - The browser gets `public, max-age=` (the shorter of the Shared Renderer TTL and 1 hour). Purge only affects the Shared
///   Renderer cache; what already reached the browser is used until it expires there
/// - R2 is read only from the locations declared with [`App::shared_r2`]
/// - It lives outside the deploy (R2, etc.), so [`bundled`] and `.until_deploy()` do not take one
pub struct CachedApi {
    pattern: Pattern,
    load: CachedLoad,
    cache: CachePolicy,
    not_found_ttl: u32,
    tags: fn(&RouteParams) -> Vec<String>,
}

/// A [`CachedApi`] whose cache has not been chosen yet. `D` is whether the handler receives the shared data ([`shared`]) or
/// not ([`bundled`]).
#[must_use = "choose the cache with `.cache(…)` or, at `bundled(…)`, `.until_deploy()`"]
pub struct CachedApiAt<D = Live> {
    pattern: Pattern,
    load: CachedLoad,
    _data: std::marker::PhantomData<D>,
}

impl CachedApi {
    /// Cache-Tag. `Purge::Tag` purges them together. Hermet always adds the `path:<path>` tag.
    pub fn tags(mut self, tags: fn(&RouteParams) -> Vec<String>) -> Self {
        self.tags = tags;
        self
    }

    /// How long a 404 (`None`) is kept (seconds). 60 unless it is written.
    pub fn not_found_ttl(mut self, seconds: u32) -> Self {
        self.not_found_ttl = seconds;
        self
    }
}

impl<D> CachedApiAt<D> {
    fn with(self, cache: CachePolicy) -> CachedApi {
        CachedApi {
            pattern: self.pattern,
            load: self.load,
            cache,
            not_found_ttl: 60,
            tags: |_| Vec::new(),
        }
    }

    /// How long to keep it in Workers Cache (same as pages; Q4 of the tree in plan chapter 4).
    pub fn cache(self, cache: Cache) -> CachedApi {
        self.with(CachePolicy::Chosen(cache))
    }
}

impl CachedApiAt<Bundled> {
    /// Kept until the next deploy. Only what is from the Worker alone can choose this (same as a page's `until_deploy`; D18).
    pub fn until_deploy(self) -> CachedApi {
        self.with(CachePolicy::UntilDeploy)
    }
}

/// The path of an API that answers only a logged-in user ([`logged_in`], [`only_for`]).
#[must_use]
pub struct LoggedInRoute<'a> {
    path: &'a str,
    only_for: Option<Vec<Member>>,
}

/// The path of an API for a logged-in user, for [`Api::get`] and [`Api::post`]: a guest gets 401, and the handler receives
/// [`context::LoggedInApiGet`] or [`context::LoggedInApiPost`], whose session is a `&Session`. Never cached. See
/// [`LoggedInApi`] for a GET.
///
/// Such an answer has no cache to choose:
///
/// ```compile_fail,E0599
/// use hermet::{logged_in, Api, Cache, Text};
/// let _ = Api::get(logged_in("/me.json"), |ctx| async move { Ok(Text::json(&ctx.session().user.id)?) }).cache(Cache::Ttl(60));
/// ```
pub fn logged_in(path: &str) -> LoggedInRoute<'_> {
    LoggedInRoute {
        path,
        only_for: None,
    }
}

/// As [`logged_in`], for these member types only: a guest gets 401 and another member type 403, without the handler.
///
/// `Api::get(only_for([EDITOR], "/report"), report)`, `Api::post(only_for([EDITOR], "/approve"), approve)`. This is the one
/// place an API says its member types; a page and a form say them with `.only_for(…)`. Written after the API, the member
/// types come too late to give its handler a `&Session`, so that does not compile:
///
/// ```compile_fail,E0277
/// use hermet::{logged_in, Api, Member, Text};
/// const EDITOR: Member = Member::new("editor");
/// let _ = Api::get(logged_in("/report"), |_ctx| async { Ok(Text::plain("")) }).only_for([EDITOR]);
/// ```
pub fn only_for(members: impl IntoIterator<Item = Member>, path: &str) -> LoggedInRoute<'_> {
    LoggedInRoute {
        path,
        only_for: Some(members.into_iter().collect()),
    }
}

/// The path of an API or a form for someone Cloudflare Access let in ([`cloudflare_access`]).
#[must_use]
pub struct AccessRoute<P> {
    app: crate::AccessApp,
    path: P,
}

/// The path of an API or a form for the people an application of Cloudflare Access lets in, for [`Api::get`],
/// [`Api::post`] and [`Form::at`]: anyone else gets 403, and the handler receives [`context::AccessApiGet`],
/// [`context::AccessApiPost`] or [`context::AccessForm`], whose `identity()` says who it is
/// ([`AccessIdentity`](crate::AccessIdentity)). Never cached.
///
/// ```
/// use hermet::{cloudflare_access, AccessApp, Api, Json, Reject, Text};
/// const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
/// # fn app(app: hermet::App) -> hermet::App {
/// app.api(Api::get(cloudflare_access(STAFF, "/staff/me.json"), |ctx| async move { Ok(Text::json(&ctx.identity().email())?) }))
///     .api(Api::post(cloudflare_access(STAFF, "/staff/price"), |ctx, body| async move {
///         // Access says who it is. What this person may do is the site's to say
///         if ctx.identity().email() != "owner@example.com" {
///             return Err(Reject::Forbidden);
///         }
///         Ok(Json::new(body.json::<u32>()?))
///     }))
/// # }
/// ```
///
/// **What lets a request in is the application, and nothing else.** Three routes side by side, each with its own reason:
///
/// | Written | The reason a request is let in | The handler reads |
/// |---|---|---|
/// | [`logged_in`]`("/api/cart")` | a session of the site | `ctx.session()` |
/// | [`only_for`]`([EDITOR], "/api/approve")` | the member type in that session | `ctx.session()` |
/// | `cloudflare_access(STAFF, "/api/price")` | the application `STAFF` of Cloudflare Access | `ctx.identity()` |
///
/// Being let in by Access starts no session and gives no member type, and a session of the site does not let anyone in
/// here. A site that links the two writes that link itself. So neither handler has the other's word:
///
/// ```compile_fail,E0599
/// use hermet::{cloudflare_access, AccessApp, Api, Json};
/// const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
/// let _ = Api::post(cloudflare_access(STAFF, "/api/price"), |ctx, _body| async move { Ok(Json::new(ctx.session().user.id.clone())) });
/// ```
///
/// ```compile_fail,E0599
/// use hermet::{logged_in, Api, Json};
/// let _ = Api::post(logged_in("/api/cart"), |ctx, _body| async move { Ok(Json::new(ctx.identity().email().to_string())) });
/// ```
///
/// ```compile_fail,E0308
/// use hermet::{cloudflare_access, Member};
/// const EDITOR: Member = Member::new("editor");
/// let _ = cloudflare_access(EDITOR, "/api/price");
/// ```
///
/// **How it is checked.** On every request the Gate verifies the token Access adds (`Cf-Access-Jwt-Assertion`): its
/// signature against the team's keys, its issuer, the application's AUD tag and its times. It does so wherever the request
/// came in, so a `workers.dev` address or a preview URL that Access does not guard answers 403. A service token is
/// refused: it is a program, not a person. When the team's keys cannot be read, the answer is 503.
///
/// A person Access has let in keeps that for the length of the application's session: a policy that is changed, or a person
/// who is removed, can take until then to show here.
pub fn cloudflare_access<P>(app: crate::AccessApp, path: P) -> AccessRoute<P> {
    AccessRoute { app, path }
}

impl<T: AsRef<str> + ?Sized, F, Fut, R> ApiRoute<F, (Fut, R)> for AccessRoute<&T>
where
    F: Fn(context::AccessApiGet) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<R, Reject>> + 'static,
    R: PrivateReply,
{
    type At = AccessApi;
    fn get_at(self, handle: F) -> AccessApi {
        let load = R::load(handle, |call| match call.who {
            Who::Access(identity) => Some(context::AccessApiGet::new(
                call.deps,
                identity,
                call.params,
                call.query,
            )),
            Who::User(_) => None,
        });
        AccessApi(LoggedInApi {
            pattern: Pattern::parse(self.path.as_ref()),
            load,
            only_for: None,
            access: Some(AccessGuard::new(self.app)),
            limits: Vec::new(),
        })
    }
}

impl<F, Fut, R> ApiRoute<F, (Fut, R)> for LoggedInRoute<'_>
where
    F: Fn(context::LoggedInApiGet) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<R, Reject>> + 'static,
    R: PrivateReply,
{
    type At = LoggedInApi;
    fn get_at(self, handle: F) -> LoggedInApi {
        let load = R::load(handle, |call| match call.who {
            Who::User(session) => Some(context::LoggedInApiGet::new(
                call.deps,
                session,
                call.params,
                call.query,
            )),
            Who::Access(_) => None,
        });
        LoggedInApi {
            pattern: Pattern::parse(self.path),
            load,
            only_for: self.only_for,
            access: None,
            limits: Vec::new(),
        }
    }
}

/// Who asks for an answer per user, as the Gate found out: what the route says it looks at, and only that.
enum Who {
    User(Session),
    Access(std::rc::Rc<crate::AccessIdentity>),
}

/// A request for an answer per user, once the Gate has let it in.
#[doc(hidden)]
pub struct PrivateCall {
    deps: GetDeps,
    who: Who,
    params: RouteParams,
    query: Query,
}

type PrivateFn<T> = Box<dyn Fn(PrivateCall) -> Boxed<std::result::Result<Option<T>, Reject>>>;
/// Makes the handler's context. `None` when the call is another kind of route's, which the Gate does not do.
type PrivateContext<C> = fn(PrivateCall) -> Option<C>;

#[doc(hidden)]
pub enum PrivateLoad {
    Text(PrivateFn<Text>),
    File(PrivateFn<File>),
}

/// What the handler of a GET API at [`logged_in`], [`only_for`] or [`cloudflare_access`] returns: [`Text`] or [`File`], or `Option` of it (`None`
/// is a 404). JSON is `Text::json(&value)?`.
#[diagnostic::on_unimplemented(
    message = "a handler at this route cannot return `{Self}`",
    label = "not `Text` or `File`",
    note = "return `Text` (`Text::json(&value)?`, …) or `File` (`File::r2(…)`, `File::bytes(…)`); `Option` of it answers 404 for `None`"
)]
pub trait PrivateReply: Sized {
    #[doc(hidden)]
    fn load<
        C: 'static,
        F: Fn(C) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Self, Reject>> + 'static,
    >(
        f: F,
        context: PrivateContext<C>,
    ) -> PrivateLoad;
}
fn private_fn<C: 'static, T: 'static>(
    context: PrivateContext<C>,
    call: impl Fn(C) -> Boxed<std::result::Result<Option<T>, Reject>> + 'static,
) -> PrivateFn<T> {
    Box::new(move |asked| match context(asked) {
        Some(ctx) => call(ctx),
        None => Box::pin(async { Err(Reject::Forbidden) }),
    })
}
impl PrivateReply for Option<Text> {
    fn load<
        C: 'static,
        F: Fn(C) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Self, Reject>> + 'static,
    >(
        f: F,
        context: PrivateContext<C>,
    ) -> PrivateLoad {
        PrivateLoad::Text(private_fn(context, move |ctx| Box::pin(f(ctx))))
    }
}
impl PrivateReply for Text {
    fn load<
        C: 'static,
        F: Fn(C) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Self, Reject>> + 'static,
    >(
        f: F,
        context: PrivateContext<C>,
    ) -> PrivateLoad {
        PrivateLoad::Text(private_fn(context, move |ctx| {
            let fut = f(ctx);
            Box::pin(async move { fut.await.map(Some) })
        }))
    }
}
impl PrivateReply for Option<File> {
    fn load<
        C: 'static,
        F: Fn(C) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Self, Reject>> + 'static,
    >(
        f: F,
        context: PrivateContext<C>,
    ) -> PrivateLoad {
        PrivateLoad::File(private_fn(context, move |ctx| Box::pin(f(ctx))))
    }
}
impl PrivateReply for File {
    fn load<
        C: 'static,
        F: Fn(C) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Self, Reject>> + 'static,
    >(
        f: F,
        context: PrivateContext<C>,
    ) -> PrivateLoad {
        PrivateLoad::File(private_fn(context, move |ctx| {
            let fut = f(ctx);
            Box::pin(async move { fut.await.map(Some) })
        }))
    }
}

/// What the handler of a GET API at a path alone returns: a value, sent as JSON (`None` is `null`, with 200).
#[diagnostic::on_unimplemented(
    message = "a handler at a path alone returns a value to send as JSON, and `{Self}` is not one",
    label = "a path alone answers JSON",
    note = "`Text` and `File` go with who gets them: `shared(…)` or `bundled(…)` (the same for everyone, cached), `logged_in(…)` or `only_for(…)` (per user, never cached)",
    note = "for a value of your own, add `#[derive(serde::Serialize)]` to its type"
)]
pub trait JsonValue: serde::Serialize {}
#[diagnostic::do_not_recommend]
impl<T: serde::Serialize> JsonValue for T {}

/// A file a GET API answers with ([`Api::get`]). The handler returns only "which file to return"; Hermet handles Range, headers,
/// and how the body is streamed.
pub struct File {
    kind: FileKind,
    source: FileSource,
    inline: bool,
    filename: Option<String>,
}

enum FileSource {
    /// An R2 bucket (binding name) and key. Read by range and streamed without loading it all into Wasm memory
    R2 { bucket: String, key: String },
    /// Bytes built locally (exports, etc. Put large ones in R2)
    Bytes(Vec<u8>),
}

impl File {
    /// An R2 object. `bucket` is the R2 binding: a typed constant (`hermet::bindings!()`) or its plain name (any string;
    /// `[[r2_buckets]]` in wrangler.toml); a D1 or KV constant does not compile. 404 if the object does not exist.
    pub fn r2(kind: FileKind, bucket: impl crate::BindingName<crate::R2>, key: &str) -> File {
        File {
            kind,
            source: FileSource::R2 {
                bucket: bucket.binding_name().to_string(),
                key: key.to_string(),
            },
            inline: kind.inline_by_default(),
            filename: None,
        }
    }

    /// Bytes built locally.
    pub fn bytes(kind: FileKind, body: Vec<u8>) -> File {
        File {
            kind,
            source: FileSource::Bytes(body),
            inline: kind.inline_by_default(),
            filename: None,
        }
    }

    /// Returns it as a file to save (`Content-Disposition: attachment`). The name is optional.
    pub fn download_as(mut self, filename: &str) -> File {
        self.inline = false;
        self.filename = Some(filename.to_string());
        self
    }
}

/// An answer per user: what [`Api::get`] makes at [`logged_in`] or [`only_for`].
///
/// - Runs only in the Gate. Never enters the cache; responses always have `Cache-Control: private, no-store`
/// - **Every request is checked against the session, each Range request included** (and `only_for(…)`). The URL does not
///   change. Guests get 401, member types not allowed get 403. Status codes only: an `<audio>` sent to the login page could
///   not come back
/// - Same origin only (same as `Api::get` at a path alone). Everything else gets 403
/// - A [`File`] answers Range (206, `Content-Range`, 416 when out of range), with its type from the `FileKind` allow list and
///   `Content-Disposition`. A Range with `If-Range` is ignored, and the whole file is returned with 200 (no ETag is sent yet,
///   so it cannot be checked; this keeps new fragments of a replaced file from being returned as the continuation of the
///   previous version). A [`Text`] is returned whole
/// - Adds `Content-Security-Policy: default-src 'none'; sandbox` and `nosniff`
/// - Without a session the handler is not called, so a handler for one user's data cannot be reached by a guest by mistake
pub struct LoggedInApi {
    pattern: Pattern,
    load: PrivateLoad,
    only_for: Option<Vec<Member>>,
    /// Of an [`AccessApi`], which is looked at in place of the session
    access: Option<AccessGuard>,
    limits: Vec<crate::Limit>,
}

impl LoggedInApi {
    /// As [`Api::only_for`]: says where the member types go.
    #[doc(hidden)]
    pub fn only_for<M: OnlyForIsOnTheRoute>(self, _members: M) -> Self {
        unreachable!("no type is OnlyForIsOnTheRoute")
    }

    /// A limit at the entrance, as [`Api::limit`]: applied after who may call it (401 and 403) and the query (400), before
    /// the handler. A request for a part of a file (Range) is a request like any other, and is counted. On a route with a
    /// `{name}` in its path, the count is the route's: `/audio/1` and `/audio/2` are counted together at `/audio/{id}`.
    pub fn limit(mut self, limit: crate::Limit) -> Self {
        self.limits.push(limit);
        self
    }
}

/// An answer per person Cloudflare Access let in: what [`Api::get`] makes at [`cloudflare_access`].
///
/// As [`LoggedInApi`], with the application of Access in place of the session: it runs only in the Gate, on every request,
/// each Range request included; it is never cached; and it answers the same site only. Anyone else gets 403.
pub struct AccessApi(LoggedInApi);

impl AccessApi {
    /// A limit at the entrance, as [`LoggedInApi::limit`]. `per_client()` counts each person by
    /// [`subject`](crate::AccessIdentity::subject).
    pub fn limit(self, limit: crate::Limit) -> Self {
        AccessApi(self.0.limit(limit))
    }
}

/// Never met: `Download`, as 0.13.0 had it, says at compile time what it is now.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`Download` is now part of `Api::get`, with who gets the answer on the path",
    label = "written as `.api(Api::get(…))`",
    note = "`.download(Download::private(\"/x\", handler))` is `.api(Api::get(logged_in(\"/x\"), handler))`, and with `.only_for([EDITOR])` it is `.api(Api::get(only_for([EDITOR], \"/x\"), handler))`",
    note = "`Download::public` and `Download::public_file` are `Api::get(shared(\"/x\"), handler)`, and `Download::bundled` is `Api::get(bundled(\"/x\"), handler)`"
)]
pub trait DownloadIsApiGet {}

/// Not a way to write it: says what each of its functions is now ([`Api::get`]).
///
/// ```compile_fail,E0277
/// use hermet::{Download, Member};
/// async fn report() {}
/// let _ = Download::private("/report", report);
/// ```
#[doc(hidden)]
pub struct Download;
impl Download {
    pub fn private<F: DownloadIsApiGet>(_path: &str, _handle: F) -> LoggedInApi {
        unreachable!("no type is DownloadIsApiGet")
    }
    pub fn public<F: DownloadIsApiGet>(_path: &str, _load: F) -> CachedApiAt<Live> {
        unreachable!("no type is DownloadIsApiGet")
    }
    pub fn public_file<F: DownloadIsApiGet>(_path: &str, _load: F) -> CachedApiAt<Live> {
        unreachable!("no type is DownloadIsApiGet")
    }
    pub fn bundled<F: DownloadIsApiGet>(_path: &str, _load: F) -> CachedApiAt<Bundled> {
        unreachable!("no type is DownloadIsApiGet")
    }
}

/// What can be passed to `App::api`.
#[diagnostic::on_unimplemented(
    message = "`App::api` cannot take `{Self}`",
    note = "an `Api::get` at `shared(…)` or `bundled(…)` chooses its cache first: `.cache(Cache::Ttl(300))`, or `.until_deploy()` at `bundled(…)`"
)]
pub trait IntoApi {
    #[doc(hidden)]
    fn add_to<L: SiteLocale>(self, app: App<L>) -> App<L>;
}
impl IntoApi for Api {
    fn add_to<L: SiteLocale>(self, app: App<L>) -> App<L> {
        app.add_api(self)
    }
}
impl IntoApi for CachedApi {
    fn add_to<L: SiteLocale>(self, app: App<L>) -> App<L> {
        app.add_cached_api(self)
    }
}
impl IntoApi for AccessApi {
    fn add_to<L: SiteLocale>(self, app: App<L>) -> App<L> {
        app.add_logged_in_api(self.0)
    }
}
impl IntoApi for LoggedInApi {
    fn add_to<L: SiteLocale>(self, app: App<L>) -> App<L> {
        app.add_logged_in_api(self)
    }
}

impl Text {
    /// Public JSON. Converts the value to JSON.
    pub fn json<T: serde::Serialize>(value: &T) -> Result<Text> {
        let body = serde_json::to_string(value).map_err(|e| Error::RustError(e.to_string()))?;
        Ok(Text {
            kind: TextKind::Json,
            body,
        })
    }
}

/// How a webhook signature is verified (plan 12.1, D33). Chosen from the forms Hermet provides. There is no way for the site to write its own.
/// Secrets are passed by Workers secret name (values are not written in code). `.or(name)` also accepts the old secret during rotation.
pub struct Verify {
    kind: VerifyKind,
    secrets: Vec<&'static str>,
}

enum VerifyKind {
    Stripe,
    Hmac(&'static str),
}

impl Verify {
    /// Stripe's form (`Stripe-Signature: t=…,v1=…`). Refused if the timestamp is more than 5 minutes from now.
    pub fn stripe(secret: &'static str) -> Verify {
        Verify {
            kind: VerifyKind::Stripe,
            secrets: vec![secret],
        }
    }

    /// A form where `header` carries the HMAC-SHA256 of the body in hex or Base64 (it may start with `sha256=`).
    /// It has no timestamp, so it cannot prevent replay. The handler tells a second delivery of the same event apart.
    pub fn hmac_sha256(header: &'static str, secret: &'static str) -> Verify {
        Verify {
            kind: VerifyKind::Hmac(header),
            secrets: vec![secret],
        }
    }

    /// While rotating secrets, also accept another secret (a secret name). The first secret is required (without it, everything is 500);
    /// secrets added here are optional. Put the new secret first and the old one in `.or`.
    pub fn or(mut self, secret: &'static str) -> Verify {
        self.secrets.push(secret);
        self
    }
}

/// A webhook body that passed verification (raw bytes).
pub struct WebhookBody(Vec<u8>);

impl WebhookBody {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Parses it as JSON. 400 if it cannot be parsed.
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> std::result::Result<T, Reject> {
        serde_json::from_slice(&self.0).map_err(|_| Reject::BadRequest)
    }
}

type WebhookFn =
    Box<dyn Fn(context::Webhook, WebhookBody) -> Boxed<std::result::Result<(), Reject>>>;

/// A webhook entry point (plan 12.1, D33). Another service reports events by POST.
///
/// - POST only. Fixed paths only. Body up to 1 MiB (413 beyond that)
/// - The handler is called **only after the signature is verified**. If it fails, 400 (the reason goes only to the log). If the secret is not configured, 500 (nothing passes)
/// - Requests from a browser (with `Sec-Fetch-Site`) get 403. `Origin` alone is not a reason to refuse
/// - The handler receives [`context::Webhook`] and the verified raw body. It returns only success or `Reject`, and the response is only a status code
///   (200 on success. `Reject::Internal` is 500, and the sender retries)
/// - **The same event can arrive twice** (the sender retries when it cannot tell whether it arrived). Commit the record of the event ID and the data update
///   in the same D1 transaction (`batch`). If the ID is recorded first and the update right after it fails, the retry is discarded too
pub struct Webhook {
    pattern: Pattern,
    verify: Verify,
    handle: WebhookFn,
}

impl Webhook {
    pub fn at<F, Fut>(pattern: &str, verify: Verify, handle: F) -> Self
    where
        F: Fn(context::Webhook, WebhookBody) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<(), Reject>> + 'static,
    {
        Webhook {
            pattern: fixed_write_path(pattern),
            verify,
            handle: Box::new(move |ctx, body| Box::pin(handle(ctx, body))),
        }
    }
}

impl Webhook {
    fn into_route(self) -> ServiceRoute {
        let (pattern, secrets, hook) = (
            self.pattern.clone(),
            self.verify.secrets.clone(),
            std::rc::Rc::new(self),
        );
        ServiceRoute {
            pattern,
            secrets,
            bare: false,
            run: Box::new(move |call| {
                let hook = hook.clone();
                Box::pin(async move { webhook(&hook, call).await })
            }),
        }
    }
}

/// A POST route that another service or a program calls (a [`Webhook`], a [`crate::ProgramApi`]). What checks the request
/// is behind `run`, made where a site adds such a route: a site without one has none of it in its Worker.
pub(crate) struct ServiceRoute {
    pub(crate) pattern: Pattern,
    /// The Workers secrets its callers are checked with, which `Bindings` refuses to the site's code
    pub(crate) secrets: Vec<&'static str>,
    /// Whether what Hermet refuses has no body, the 405 of a GET too, which does not come to `run`
    pub(crate) bare: bool,
    pub(crate) run: Box<dyn Fn(ServiceCall) -> Boxed<Result<Response>>>,
}

/// A request on its way to a [`ServiceRoute`].
pub(crate) struct ServiceCall {
    pub(crate) req: Request,
    pub(crate) env: Env,
    pub(crate) deps: Deps,
    pub(crate) self_origin: String,
    /// `Allow` for a method that is not POST
    pub(crate) allow: &'static str,
}

/// GET entry points that are chosen by path shape.
#[derive(Clone, Copy)]
pub(crate) enum GetRoute<'a> {
    Page(&'a Page),
    Cached(&'a CachedApi),
    LoggedIn(&'a LoggedInApi),
}

/// The single-pass GET route resolution outcome for both the Gate and the Shared Renderer.
pub(crate) enum ResolvedGet<'a> {
    Matched(GetRoute<'a>, RouteParams, crate::locale::IslandLang),
    #[cfg(feature = "locales")]
    Redirect(String),
    #[cfg(feature = "locales")]
    LocaleNotFound,
    #[cfg(feature = "locales")]
    Broken(String),
    Unmatched,
}

/// The site's manifest (plan 5.4).
///
/// What it holds is in `AppCore`, a type of its own inside the crate: `App` is that and nothing else, so that what
/// is said of a manifest beside its contents has a place that is not one more field.
///
/// The contents have no name and no value outside the crate. A manifest does not dereference to them:
///
/// ```compile_fail
/// fn contents(app: &mut hermet::App) {
///     let _ = &mut **app;
/// }
/// ```
///
/// ```compile_fail
/// fn contents(_: &<hermet::App as std::ops::Deref>::Target) {}
/// ```
pub struct App<L = NoLocale> {
    pub(crate) core: AppCore,
    _locale: std::marker::PhantomData<fn() -> L>,
}

/// Lightweight index into `AppCore`'s GET route vectors (`pages`, `cached`, `logged_in`),
/// packed into a `usize` so `RouteTrie` stays non-generic.
#[derive(Clone, Copy)]
enum GetIndex {
    Page(usize),
    Cached(usize),
    LoggedIn(usize),
}

impl GetIndex {
    fn encode(self) -> usize {
        match self {
            Self::Page(i) => i << 2,
            Self::Cached(i) => (i << 2) | 1,
            Self::LoggedIn(i) => (i << 2) | 2,
        }
    }

    fn decode(raw: usize) -> Self {
        match raw & 3 {
            0 => Self::Page(raw >> 2),
            1 => Self::Cached(raw >> 2),
            _ => Self::LoggedIn(raw >> 2),
        }
    }
}

/// Lightweight index into `AppCore`'s POST route vectors (`services`, `forms`, `apis`),
/// packed into a `usize` so `RouteTrie` stays non-generic.
#[derive(Clone, Copy)]
enum PostIndex {
    Service(usize),
    Form(usize),
    Api(usize),
}

impl PostIndex {
    fn encode(self) -> usize {
        match self {
            Self::Service(i) => i << 2,
            Self::Form(i) => (i << 2) | 1,
            Self::Api(i) => (i << 2) | 2,
        }
    }

    fn decode(raw: usize) -> Self {
        match raw & 3 {
            0 => Self::Service(raw >> 2),
            1 => Self::Form(raw >> 2),
            _ => Self::Api(raw >> 2),
        }
    }
}

/// What a manifest holds. Every method is on [`App`]; this type has none, and no name or value of it leaves the
/// crate: `App` does not dereference to it (a test in its documentation says so), and the crate's code reads it as
/// `app.core`.
pub(crate) struct AppCore {
    generated: &'static Generated,
    pages: Vec<Page>,
    forms: Vec<FormRoute>,
    apis: Vec<Api>,
    cached: Vec<CachedApi>,
    logged_in: Vec<LoggedInApi>,
    /// Segment trie indexing `pages`, `cached`, and `logged_in` for O(depth * log k) shape validation and GET dispatch.
    get_trie: crate::route::RouteTrie,
    /// Segment trie indexing fixed GET APIs in `apis` for O(depth * log k) shape validation and dispatch.
    get_api_trie: crate::route::RouteTrie,
    /// Segment trie indexing POST routes (`services`, `forms`, and POST entries in `apis`) for O(depth * log k) shape validation and dispatch.
    post_trie: crate::route::RouteTrie,
    /// `generated.fixed_files` sorted once in `App::new` for O(log F) static-file collision checks without `HashSet`.
    fixed_files: Vec<&'static str>,
    /// The applications of Cloudflare Access that pages, forms and APIs name, in the order they were added to the `App`
    /// (`<team>/<AUD tag>, …`, with repeats): the answer to the check of the manifest says them, for the stand-in of
    /// `hermet dev`. Neither part is a secret
    access_apps: String,
    /// The routes another service or a program calls: webhooks and program APIs
    services: Vec<ServiceRoute>,
    pub(crate) sessions: Option<std::rc::Rc<Sessions>>,
    /// Which consumers this `App` registered (`App::consumer`): the number of its set in `CONSUMERS`, 0 for none.
    /// (Where this field stands moves the Wasm of a site without queues by a few bytes either way: here it is 4
    /// bytes under what it was before the field, at the end 4 over. Measured 2026-12-09.)
    consumers: u32,
    login: Option<Url>,
    shared: std::rc::Rc<SharedNames>,
    shared_r2: Vec<(&'static str, &'static str)>,
    purge_queue: Option<&'static str>,
    cron: Option<CronFn>,
    /// The handler of incoming email (`App::incoming_email`), one of `INCOMING_EMAIL`
    incoming_email: Option<&'static IncomingEmailFn>,
    island_timeout: std::time::Duration,
    own_sitemap: bool,
    /// The secrets of the login flows (`App::email_login`): `Bindings` refuses them to the site's code
    login_secrets: Vec<&'static str>,
    /// The login flows' pages per language, made when the manifest is complete, with the paths of the code page and of
    /// `then` (`App::email_login`)
    #[cfg(feature = "locales")]
    login_urls: Vec<(LoginUrls, String, String)>,
    /// On a site with languages, the preparation of the login pages per language ([`login_in_languages`]), run when the
    /// manifest is complete. Set by `App::guest_redirect` and `App::email_login`: the code is in the Worker only when
    /// the site calls one of them, not on every site with languages
    #[cfg(feature = "locales")]
    prepare_login: Option<fn(&mut App, &crate::locale::LocaleHooks)>,
    /// On a site with languages, the login page (`App::guest_redirect`) precomputed per language in `login_in_languages`
    #[cfg(feature = "locales")]
    guest_login_urls: Option<InLanguages>,
    /// On a site with languages, the login page in a resolved page language ([`App::login_page_in`]). Set
    /// by `App::guest_redirect`, as `prepare_login`
    #[cfg(feature = "locales")]
    make_login: Option<
        fn(
            &App,
            &crate::locale::LocaleHooks,
            Option<crate::locale::PageLocale>,
            &Url,
        ) -> Option<Url>,
    >,
    /// On a site with languages, what the login pages per language read ([`crate::locale::LoginHooks`]). Set by
    /// `App::guest_redirect` and `App::email_login`, as `prepare_login`
    #[cfg(feature = "locales")]
    login_hooks: Option<&'static crate::locale::LoginHooks>,
    /// Where the folders of Markdown are served (`Markdown::at`): on a site with a prefix on every language, a path
    /// without a language under one of them is looked up in the record of languages, and no other path without a route
    #[cfg(all(feature = "locales", feature = "markdown"))]
    markdown_at: Vec<&'static str>,
    /// The databases of the login flows, each once: the scheduled run removes their requests that are over
    login_dbs: Vec<crate::D1>,
    /// Which WebSocket routes this `App` registered (`App::websocket`): a bit per route, 0 for none
    pub(crate) websockets: u64,
    /// Segment trie indexing this `App`'s WebSocket routes (mapping pattern shape to `websocket::ROUTES` index).
    pub(crate) websocket_trie: crate::route::RouteTrie,
    /// The Gate's entry to the WebSocket routes. `None` for a manifest without one: nothing of them is in its Worker
    pub(crate) websocket_hooks: Option<&'static crate::websocket::WebSocketHooks>,
    /// The folders of Markdown (`App::markdown`), read by the render program. The Worker keeps none
    #[cfg(all(feature = "markdown", not(target_arch = "wasm32")))]
    markdown: Vec<crate::markdown::MarkdownFolder>,
    /// The languages of the site (`App::locales`). `None` for a site without: nothing of them is in its Worker
    #[cfg(feature = "locales")]
    pub(crate) locales: Option<&'static crate::locale::LocaleHooks>,
    /// What the HTML of a page kept across deploys depends on ([`Generated::html_key`]), with, on a site with
    /// languages, what the declaration of the languages decides of a page's HTML and URL (each language's tag, prefix
    /// and direction, and the default): a deploy that changes either renders the page again
    #[cfg(feature = "locales")]
    html_key: &'static str,
    /// How the Shared Renderer calls a page's `load` on a site with languages ([`load_in_language`]); `None` without
    #[cfg(feature = "locales")]
    load_in: Option<LoadPage>,
}

/// Default time to wait for a Server Island (`App::island_timeout`; plan 8.1).
pub const ISLAND_TIMEOUT_DEFAULT: std::time::Duration = std::time::Duration::from_secs(5);
/// What is shown in place of a failed or timed-out Island (plan 8.1).
const ISLAND_FAILED: &str = r#"<p role="alert" lang="en" dir="ltr">Could not load.</p>"#;

impl App {
    /// The address the site's paths are added to for an absolute URL: its public origin, with its base path.
    fn public_address(&self) -> Option<Cow<'static, str>> {
        self.core
            .generated
            .public_origin
            .map(|origin| match crate::__base_path() {
                "" => Cow::Borrowed(origin),
                base => Cow::Owned(format!("{origin}{base}")),
            })
    }

    pub fn new(generated: &'static Generated) -> Self {
        let generated = crate::with_named_files(generated);
        crate::set_head(generated.head);
        crate::set_base_path(generated.base_path);
        let fixed_files = if generated.fixed_files.is_empty() {
            Vec::new()
        } else {
            let mut v = generated.fixed_files.to_vec();
            v.sort_unstable();
            v
        };
        App {
            _locale: std::marker::PhantomData,
            core: AppCore {
                #[cfg(feature = "locales")]
                locales: None,
                #[cfg(feature = "locales")]
                html_key: generated.html_key,
                #[cfg(feature = "locales")]
                load_in: None,
                generated,
                pages: Vec::new(),
                forms: Vec::new(),
                apis: Vec::new(),
                cached: Vec::new(),
                logged_in: Vec::new(),
                get_trie: crate::route::RouteTrie::new(),
                get_api_trie: crate::route::RouteTrie::new(),
                post_trie: crate::route::RouteTrie::new(),
                fixed_files,
                access_apps: String::new(),
                services: Vec::new(),
                sessions: None,
                login: None,
                shared: Default::default(),
                shared_r2: Vec::new(),
                purge_queue: None,
                cron: None,
                incoming_email: None,
                island_timeout: ISLAND_TIMEOUT_DEFAULT,
                own_sitemap: false,
                login_secrets: Vec::new(),
                #[cfg(feature = "locales")]
                login_urls: Vec::new(),
                #[cfg(feature = "locales")]
                prepare_login: None,
                #[cfg(feature = "locales")]
                guest_login_urls: None,
                #[cfg(feature = "locales")]
                make_login: None,
                #[cfg(feature = "locales")]
                login_hooks: None,
                #[cfg(all(feature = "locales", feature = "markdown"))]
                markdown_at: Vec::new(),
                login_dbs: Vec::new(),
                consumers: 0,
                websockets: 0,
                websocket_trie: crate::route::RouteTrie::new(),
                websocket_hooks: generated.websocket_classes.map(|classes| classes.0),
                #[cfg(all(feature = "markdown", not(target_arch = "wasm32")))]
                markdown: Vec::new(),
            },
        }
    }

    /// Declares the site's languages: the type that `#[derive(Locale)]` made, named in the manifest's return type.
    /// Needs the Cargo feature `locales` of hermet (`features = ["locales"]`): without it, this does not compile.
    ///
    /// ```ignore
    /// pub fn app() -> App<Lang> {
    ///     App::new(hermet::generated!())
    ///         .locales()
    ///         .page(Page::at("/about", pages::about::load).until_deploy())
    /// }
    /// ```
    ///
    /// Every page is then at the path of each language (`/about` and `/ja/about`; with a prefix on every language,
    /// `/en/about` and `/ja/about`, and `/about` redirects to one of them), unless it says otherwise (`.only_in(…)`,
    /// `.unlocalized()`). `.locales::<Lang>()` is the same.
    ///
    /// A page given as a closure takes the language type from [`App::routes`], so `ctx` needs no type and the language is
    /// written once. Here `.locales::<Lang>()` is written with the type: the compiler reads the closures before it knows
    /// the manifest's return type.
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
    /// # use pages::View;
    /// use hermet::{App, Cache, Generated, Page};
    /// fn app(generated: &'static Generated) -> App<Lang> {
    ///     let site = App::new(generated).locales::<Lang>();
    ///     let routes = site.routes();
    ///     site.page(
    ///         Page::at(routes.shared("/hello"), |ctx| async move {
    ///             let _greeting = match ctx.locale() {
    ///                 Lang::En => "Hello",
    ///                 Lang::Ja => "こんにちは",
    ///             };
    ///             Ok(View)
    ///         })
    ///         .cache(Cache::Ttl(300)),
    ///     )
    /// }
    /// ```
    ///
    /// ```compile_fail,E0599
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
    /// // Taken before the languages: its pages read none
    /// fn app(generated: &'static hermet::Generated) -> hermet::App<Lang> {
    ///     let site = hermet::App::new(generated);
    ///     let routes = site.routes();
    ///     site.locales::<Lang>().page(hermet::Page::at(routes.shared("/x"), |ctx| async move { let _ = ctx.locale(); Ok(pages::View) }).cache(hermet::Cache::None))
    /// }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
    /// // Taken from a site in other languages
    /// fn add(site: hermet::App<Lang>, other: &hermet::App<Other>) -> hermet::App<Lang> {
    ///     let routes = other.routes();
    ///     site.page(hermet::Page::at(routes.shared("/x"), |ctx| async move { let _ = ctx.locale(); Ok(pages::View) }).cache(hermet::Cache::None))
    /// }
    /// ```
    ///
    /// `.only_in(…)` and `.unlocalized()` come after the cache, as in the README's example:
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// use hermet::{App, Cache, Page};
    /// fn pages(app: App<Lang>) -> App<Lang> {
    ///     app.page(Page::at("/campaign", hermet::html!("testdata/html/Languages.html")).cache(Cache::Ttl(300)).only_in([Lang::Ja]))
    ///         .page(Page::at("/legal", hermet::html!("testdata/html/Terms.html")).cache(Cache::Ttl(300)).unlocalized())
    /// }
    /// ```
    ///
    /// A page's language type is checked against the site's when the page is added:
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// use hermet::{App, Page};
    /// // A page whose load reads no language (in every language), one whose load reads Lang, and one in one language
    /// fn add(app: App<Lang>, every: Page, reads: Page<Lang>, one: Page) -> App<Lang> {
    ///     app.page(every).page(reads.only_in([Lang::Ja])).page(one.unlocalized())
    /// }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // A page whose load reads a language, on a site without languages
    /// fn add(app: hermet::App, page: hermet::Page<Lang>) -> hermet::App { app.page(page) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// // A page in the languages of another type
    /// fn add(app: hermet::App<Other>, page: hermet::Page<Lang>) -> hermet::App<Other> { app.page(page) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// // One page in one language, on a site that has no languages to choose from
    /// fn add(app: hermet::App, page: hermet::Page) -> hermet::App { app.page(page.unlocalized()) }
    /// ```
    ///
    /// A page at its path only may have a `load` that reads the language: it receives the default language. Its
    /// language type is still the site's:
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// fn add(app: hermet::App<Lang>, status: hermet::Page<Lang>) -> hermet::App<Lang> { app.page(status.unlocalized()) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// // A page whose load reads another language type, at its path only
    /// fn add(app: hermet::App<Lang>, page: hermet::Page<Other>) -> hermet::App<Lang> { app.page(page.unlocalized()) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // A page whose load reads a language, at its path only, on a site without languages
    /// fn add(app: hermet::App, page: hermet::Page<Lang>) -> hermet::App { app.page(page.unlocalized()) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // A page at its path only is in no language
    /// fn both(page: hermet::Page) { let _ = page.unlocalized().only_in([Lang::Ja]); }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // The same, for a page whose load reads the language
    /// fn both(page: hermet::Page<Lang>) { let _ = page.unlocalized().only_in([Lang::Ja]); }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // A page in some languages is not at its path only as well
    /// fn both(page: hermet::Page) { let _ = page.only_in([Lang::Ja]).unlocalized(); }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // The same, for a page whose load reads the language
    /// fn both(page: hermet::Page<Lang>) { let _ = page.only_in([Lang::Ja]).unlocalized(); }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// // Marked twice
    /// fn twice(page: hermet::Page) { let _ = page.unlocalized().unlocalized(); }
    /// ```
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja, Fr }
    /// // Languages given twice: the second list is the page's
    /// fn add(app: hermet::App<Lang>, page: hermet::Page<Lang>) -> hermet::App<Lang> { app.page(page.only_in([Lang::Ja]).only_in([Lang::Fr])) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// // Languages of another type than the one the load reads
    /// fn other(page: hermet::Page<Lang>) { let _ = page.only_in([Other::Fr]); }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// // The same, given twice
    /// fn other(page: hermet::Page) { let _ = page.only_in([Lang::Ja]).only_in([Other::Fr]); }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// // A page in languages of another type than the site's
    /// fn add(app: hermet::App<Lang>, page: hermet::Page) -> hermet::App<Lang> { app.page(page.only_in([Other::Fr])) }
    /// ```
    ///
    /// ```compile_fail,E0080
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // A page in no language (stopped when the code is built: `cargo build`, `hermet build`, `hermet check --full`).
    /// // The types are right: what stops it is the check of the list (E0080, the evaluation of a constant)
    /// fn none(page: hermet::Page) -> hermet::Page<hermet::OnlyIn<Lang>> { page.only_in([]) }
    /// let _ = none as fn(hermet::Page) -> hermet::Page<hermet::OnlyIn<Lang>>;
    /// ```
    ///
    /// ```compile_fail,E0599
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // The languages are declared once
    /// fn twice(app: hermet::App<Lang>) { let _ = app.locales::<Lang>(); }
    /// ```
    ///
    /// ```compile_fail,E0599
    /// // A page of a site without languages has none to read
    /// fn read(ctx: hermet::context::Page) { let _ = ctx.locale(); }
    /// ```
    ///
    /// A Server Island reads the language of the page it is on (the default language on a page marked `.unlocalized()`):
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// use hermet::context;
    /// fn island(ctx: context::ServerIsland<Lang>) -> Lang { ctx.locale() }
    /// fn island_with_query(ctx: &context::ServerIslandWithQuery<Lang>) -> (Lang, &hermet::Query) { (ctx.locale(), ctx.query()) }
    /// ```
    ///
    /// ```compile_fail,E0599
    /// // An Island of a site without languages has none to read
    /// fn read(ctx: hermet::context::ServerIsland) { let _ = ctx.locale(); }
    /// ```
    ///
    /// A form's handler that reads the language takes `context::Form<Lang>` and is registered with
    /// [`Form::at`]: the language is the one the page sent with the form (`{hermet:lang-field}`). A form whose handler
    /// takes `context::Form` is as on a site without languages.
    ///
    /// ```
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// use hermet::{context, App, Form, FormData, Redirect, Reject};
    /// async fn receive(ctx: context::Form<Lang>, _form: FormData) -> Result<Redirect, Reject> {
    ///     let _: Lang = ctx.locale();
    ///     Err(Reject::BadRequest)
    /// }
    /// fn add(app: App<Lang>) -> App<Lang> { app.form(Form::at("/contact", receive)) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Other { #[locale(default)] En, Fr }
    /// // A form whose handler reads another language type than the site's
    /// use hermet::{context, App, Form, FormData, Redirect, Reject};
    /// async fn receive(_ctx: context::Form<Other>, _form: FormData) -> Result<Redirect, Reject> { Err(Reject::BadRequest) }
    /// fn add(app: App<Lang>) -> App<Lang> { app.form(Form::at("/contact", receive)) }
    /// ```
    ///
    /// ```compile_fail,E0277
    /// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
    /// // A form that reads a language, on a site that declares none
    /// use hermet::{context, App, Form, FormData, Redirect, Reject};
    /// async fn receive(_ctx: context::Form<Lang>, _form: FormData) -> Result<Redirect, Reject> { Err(Reject::BadRequest) }
    /// fn add(app: App) -> App { app.form(Form::at("/contact", receive)) }
    /// ```
    ///
    /// An Island whose language type is not the site's stops the manifest when it is complete: `hermet build` reports
    /// it (`build.manifest`), and a Worker built otherwise stops at its first request. The pages are put together from
    /// templates and layouts written apart from the manifest, so the compiler does not see it. On the page a form shows
    /// for input that was not accepted ([`InvalidPage`]), an Island that takes a language stops the build of the code.
    ///
    /// Stops at startup if the type has more than 64 languages, if a route already added is at the path of a language
    /// (`/ja/…`, which the routing per language never gives it), or if a file in `public/` is at the path of a page
    /// in a language (`public/ja/about.html` for `/ja/about`: Static Assets would answer it before the page).
    #[cfg(feature = "locales")]
    pub fn locales<L: Locale>(mut self) -> App<L> {
        let hooks = crate::locale::HooksOf::<L>::HOOKS;
        assert!(
            (hooks.count)() <= 64,
            "a site has at most 64 languages: {} has {}",
            std::any::type_name::<L>(),
            (hooks.count)()
        );
        for pattern in self.get_routes().chain(self.post_routes()) {
            refuse_language_path(hooks, "route", pattern);
        }
        // What App::page checks on a site with languages, for the pages added before: the same whichever comes first
        for page in &self.core.pages {
            refuse_page_in_languages(hooks, page, &self.core.fixed_files);
        }
        self.core.locales = Some(hooks);
        self.core.load_in = Some(load_in_language as LoadPage);
        if !self.core.html_key.is_empty() {
            self.core.html_key =
                Box::leak((hooks.kept_html_key)(self.core.html_key).into_boxed_str());
        }
        App {
            core: self.core,
            _locale: std::marker::PhantomData,
        }
    }

    /// Without the feature `locales`: does not compile, and says how to turn the feature on.
    #[cfg(not(feature = "locales"))]
    #[doc(hidden)]
    pub fn locales<L: Locale>(self) -> App<L>
    where
        L: crate::locale::LocalesFeature,
    {
        App {
            core: self.core,
            _locale: std::marker::PhantomData,
        }
    }
}

/// On a site with languages: stops at startup when a route is at the path of a language (`/ja/…`). The routing per
/// language takes such a path as the language's, so the route would never get the request.
#[cfg(feature = "locales")]
#[inline(never)]
fn refuse_language_path(hooks: &crate::locale::LocaleHooks, kind: &str, pattern: &Pattern) {
    let source = pattern.source();
    let first = source
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("");
    if let Some(tag) = (hooks.prefix_of)(first) {
        panic!("{kind} path {source} starts with /{first}/, the path of the language {tag}: the routing per language gives such a path to the pages in {tag}, and never to this {kind}. Use another path");
    }
}

/// On a site with languages: stops at startup on what a page cannot be there. Called by `App::page` for a page added
/// after `App::locales`, and by `App::locales` for the pages added before, so the order of the two does not matter.
#[cfg(feature = "locales")]
#[inline(never)]
fn refuse_page_in_languages(
    hooks: &crate::locale::LocaleHooks,
    page: &Page,
    fixed_files: &[&'static str],
) {
    refuse_files_at_language_paths(hooks, &page.pattern, page.langs, fixed_files);
    if page.langs == PageLangs::UNLOCALIZED {
        return;
    }
    // A page in each language writes the language of its path: a `lang` written as text would say one language on all
    // of them. A page marked .unlocalized() keeps what it writes
    if page.body.language & hermet_syntax::PAGE_LANGUAGE_WRITTEN != 0 {
        panic!("page {} is in each of the site's languages, and its template writes lang or dir on <html> as text, the same in every language: write <html lang=\"{{hermet:lang}}\" dir=\"{{hermet:dir}}\">, or mark the page .unlocalized() if it is one page in one language", page.pattern.source());
    }
}

/// On a site with languages: stops at startup when a file in `public/` is at the path of a page in one of its
/// languages (`/ja/about`), which Static Assets would answer before the Worker.
#[cfg(feature = "locales")]
#[inline(never)]
fn refuse_files_at_language_paths(
    hooks: &crate::locale::LocaleHooks,
    pattern: &Pattern,
    langs: PageLangs,
    fixed_files: &[&'static str],
) {
    // A route with {param} is never at a file's path (fixed_file_refusal)
    if fixed_files.is_empty() || langs == PageLangs::UNLOCALIZED || pattern.has_params() {
        return;
    }
    let source = pattern.source();
    let top = source == "/";
    let mut candidate = String::new();
    for index in 0..(hooks.count)() {
        let Some(prefix) = (hooks.prefix_at)(index) else {
            continue;
        };
        if !langs.has(index) {
            continue;
        }
        candidate.clear();
        candidate.push('/');
        candidate.push_str(prefix);
        // The top page in a language is at /ja, with nothing after the prefix
        if !top {
            candidate.push_str(&source);
        }
        if let Ok(idx) = fixed_files.binary_search(&candidate.as_str()) {
            panic!(
                "{} (the page {} in a language)",
                crate::route::fixed_file_problem("page", fixed_files[idx]),
                source
            );
        }
    }
}

/// On a complete manifest without languages: stops at startup when a page's template writes `{hermet:lang}` or
/// `{hermet:dir}`, which have no language to write, or `{hermet:lang-field}`, which has no language to send.
#[cfg(feature = "locales")]
#[inline(never)]
fn refuse_language_without_languages(pages: &[Page]) {
    if let Some(page) = pages
        .iter()
        .find(|page| page.body.language & hermet_syntax::PAGE_LANGUAGE_PLACEHOLDER != 0)
    {
        panic!("page {} writes {{hermet:lang}} or {{hermet:dir}}, and the site declares no languages (App::locales): write the language as text (<html lang=\"en\">), or declare the site's languages", page.pattern.source());
    }
    if let Some(page) = pages
        .iter()
        .find(|page| page.body.language & hermet_syntax::PAGE_LANG_FIELD != 0)
    {
        panic!("page {} writes {{hermet:lang-field}}, and the site declares no languages (App::locales): a form of a site without languages sends no language. Take the field out of the template, or declare the site's languages", page.pattern.source());
    }
}

/// On a complete manifest: stops at startup when a page has a Server Island whose context takes a language type other
/// than the site's (`site`; `None` for a site without languages). The pages are put together from templates and layouts
/// that are written apart from the manifest, so this is checked here, once the site's type is known, and not by the
/// compiler. An Island that takes no language is on every page.
#[cfg(feature = "locales")]
#[inline(never)]
fn refuse_islands_of_other_languages(
    pages: &[Page],
    site: Option<(std::any::TypeId, &'static str)>,
) {
    for page in pages {
        for island in &page.body.islands {
            let Some((of, name)) = island.locale else {
                continue;
            };
            match site {
                Some((site, _)) if site == of => {}
                Some((_, site)) => panic!(
                    "page {}: the Server Island \"{}\" takes the language type {name}, and the site's is {site} (App::locales): an Island takes context::ServerIsland<{site}>, or context::ServerIsland without a language",
                    page.pattern.source(),
                    island.name
                ),
                None => panic!(
                    "page {}: the Server Island \"{}\" takes the language type {name}, and the site declares no languages (App::locales): declare them, or take context::ServerIsland without a language",
                    page.pattern.source(),
                    island.name
                ),
            }
        }
    }
}

/// The path to look up for a request: the path itself, and on a site with languages the path without its language
/// ([`language_lookup`], which `App::locales` puts in its place).
/// The key of the HTML of a page kept across deploys ([`Generated::html_key`]), with, on a site with languages, what
/// the declaration of its languages decides ([`AppCore::html_key`]).
#[inline(always)]
fn html_key(app: &App) -> &'static str {
    #[cfg(feature = "locales")]
    return app.core.html_key;
    #[cfg(not(feature = "locales"))]
    app.core.generated.html_key
}

/// The language the Gate resolves for a path when no GET resolution has run yet (POST form flows). Nothing on a site
/// without languages.
#[cfg(feature = "locales")]
fn island_lang(app: &App, path: &str) -> crate::locale::IslandLang {
    match resolve_get(app, path, None) {
        Ok(ResolvedGet::Matched(_, _, locale)) => locale,
        _ => None,
    }
}

#[cfg(not(feature = "locales"))]
#[inline(always)]
fn island_lang(_app: &App, _path: &str) -> crate::locale::IslandLang {}

/// Resolves a GET request's route and locale in a single pass. On a site without `App::locales`, dispatches straight to
/// `App::find_get` with no locale routing code linked.
#[cfg(feature = "locales")]
fn resolve_get<'a>(
    app: &'a App,
    path: &str,
    accept: Option<&mut dyn FnMut() -> Result<Option<String>>>,
) -> Result<ResolvedGet<'a>> {
    if let Some(hooks) = app.core.locales {
        return (hooks.resolve_get)(app, path, accept);
    }
    Ok(match app.find_get(path) {
        Some((route, params)) => ResolvedGet::Matched(route, params, None),
        None => ResolvedGet::Unmatched,
    })
}

#[cfg(not(feature = "locales"))]
#[inline(always)]
fn resolve_get<'a>(
    app: &'a App,
    path: &str,
    _accept: Option<&mut dyn FnMut() -> Result<Option<String>>>,
) -> Result<ResolvedGet<'a>> {
    Ok(match app.find_get(path) {
        Some((route, params)) => ResolvedGet::Matched(route, params, ()),
        None => ResolvedGet::Unmatched,
    })
}

/// The page a guest opened is the login page itself, in its language, and it has `only_for`: a redirect would lead back to
/// it, with a longer `next` each time, until the browser gives up. A manifest that cannot work answers 500 with the
/// reason, like `only_for_mistake`
struct LoginPageAsksForLogin;

impl App {
    /// Where a guest on the page at `path` (a request's path; `next`: with its query) is sent, reusing the already
    /// resolved `locale` from GET route resolution. `None` without a login page (401).
    fn guest_location_in(
        &self,
        path: &str,
        next: &str,
        locale: crate::locale::IslandLang,
    ) -> Option<std::result::Result<String, LoginPageAsksForLogin>> {
        let login = self.login_page_in(locale)?;
        if crate::page_path(path) == crate::page_path(login.as_str()) {
            return Some(Err(LoginPageAsksForLogin));
        }
        Some(Ok(login_location(&login, next)))
    }

    #[cfg(all(test, feature = "locales"))]
    fn guest_location(
        &self,
        path: &str,
        next: &str,
    ) -> Option<std::result::Result<String, LoginPageAsksForLogin>> {
        self.guest_location_in(path, next, island_lang(self, path))
    }

    /// The login page (`App::guest_redirect`) for a page in `locale`. `None` without a login page.
    #[cfg_attr(not(feature = "locales"), allow(unused_variables))]
    fn login_page_in(&self, locale: crate::locale::IslandLang) -> Option<Url> {
        let login = self.core.login.as_ref()?;
        // Through the function `App::guest_redirect` set: this common path has no reference to the login URLs per
        // language, which a site without a login page then does not have
        #[cfg(feature = "locales")]
        if let (Some(hooks), Some(make)) = (self.core.locales, self.core.make_login) {
            return make(self, hooks, locale, login);
        }
        Some(login.clone())
    }

    /// The login page (`App::guest_redirect`) for a visitor on the page at `path` (a request's path, without its query).
    /// Used by POST form flows where GET route resolution has not run.
    fn login_page_for(&self, path: &str) -> Option<Url> {
        let _ = self.core.login.as_ref()?;
        self.login_page_in(island_lang(self, path))
    }

    /// The login link an Island may show on the page at `path` (`GetDeps::login_url`), reusing the already resolved
    /// `locale` from GET route resolution. `None` without a login page, and on the login page itself.
    fn login_link_in(
        &self,
        path: &str,
        next: &str,
        locale: crate::locale::IslandLang,
    ) -> Option<Url> {
        self.login_page_in(locale)
            .filter(|login| login.as_str() != path)
            .and_then(|login| Url::local(&login_location(&login, next)))
    }

    #[cfg(test)]
    fn login_link(&self, path: &str, next: &str) -> Option<Url> {
        self.login_link_in(path, next, island_lang(self, path))
    }

    /// The login link an Island may show on the page a form shows again for input it did not accept (422), and where it
    /// comes back to after logging in:
    ///
    /// - when a page answers at the form's own path (`page_at_form`), that address: the 422 page is shown there, so it
    ///   is where the visitor is, whatever the Referer says (a Referer cut down to the origin would say the top page);
    /// - otherwise the page the form was sent from ([`crate::form_sent_from`]): the form at `/session` may be on the page
    ///   `/login`;
    /// - `None` when neither says where the visitor is. The page cannot be known then, and it may be the login page.
    ///
    /// The login page is in the language of that page. Also `None` without a login page, and when the form's path or the
    /// page it was sent from is the login page: the link would lead to the page it is on. A form has one path for every
    /// language, the login page's path without a language (`/login` for `/ja/login`).
    fn form_login_link(
        &self,
        form_path: &str,
        form_next: &str,
        page_at_form: bool,
        referer: Option<&str>,
        self_origin: &str,
    ) -> Option<Url> {
        let written = self.core.login.as_ref()?;
        let next = match page_at_form {
            true => form_next,
            false => crate::form_sent_from(referer, self_origin, form_path, false)?,
        };
        let login = self.login_page_for(next.split('?').next().unwrap_or(next))?;
        if written.as_str() == form_path
            || login.as_str() == form_path
            || login.as_str() == crate::page_path(next)
        {
            return None;
        }
        Url::local(&login_location(&login, next))
    }
}

/// On a site with languages: the login page (`App::guest_redirect`) and the page of each login flow's `then` are paths
/// without a language, and each flow knows its code page and its page of `then` in each language. Stops otherwise.
#[cfg(feature = "locales")]
fn login_in_languages(app: &mut App, hooks: &crate::locale::LocaleHooks) {
    let refuse_prefix = |what: &str, path: &str| {
        let first = without_query(path)
            .0
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or("");
        if let Some(tag) = (hooks.prefix_of)(first) {
            panic!("{what}: {path} starts with the prefix of the language {tag}. On a site with languages, write the path without a language (/{}): the visitor is sent to the page in their language", path.trim_start_matches('/').split_once('/').map_or("", |(_, rest)| rest));
        }
    };
    if let Some(login) = app.core.login.as_ref().map(|u| u.as_str().to_string()) {
        refuse_prefix("App::guest_redirect", &login);
        app.core.guest_login_urls = Some(in_languages(app, hooks, &login));
    }
    let default = usize::from((hooks.default_locale)().index);
    for (urls, code, then) in &app.core.login_urls {
        refuse_prefix("EmailLogin::then", then);
        let targets = LoginTargets {
            default,
            code: in_languages(app, hooks, code),
            then: in_languages(app, hooks, then),
            listed: app
                .core
                .login_hooks
                .map_or(|_, _, _| None, |login| login.listed_url),
        };
        // Made once per manifest: a flow is in one manifest
        let _ = urls.set(targets);
    }
}

/// The URL of the page at `written` (a URL without a language, with its query and fragment) in the language at `index`:
/// in that language when the page is in it, else in the site's default language, else in the first language the page
/// is in (`.only_in(…)`). The page is found by the path alone (with a `/` at its end or not), and the query and the
/// fragment are kept.
///
/// A page generated from a list (`.prerender_each`) is in the languages its URL was written in. The Worker has their
/// record, read here ([`crate::locale::LoginHooks::listed_url`]): the same choice among them. On a site with a prefix
/// on every language the record has every URL of the lists; on a site whose default language has none, it has only
/// the URLs of the login flows' `then` that are in a list. A page marked `.unlocalized()`, a path that is no page, and
/// a URL the record has in no language (or a record that cannot be read: the Gate answers there as it does for any
/// visit) stay as written.
#[cfg(feature = "locales")]
fn url_in_page_language(
    app: &App,
    hooks: &crate::locale::LocaleHooks,
    written: &str,
    index: usize,
) -> String {
    let (path, rest) = without_query(written);
    let Some((page, _)) = app.find(route_of(path)) else {
        return written.to_string();
    };
    if page.langs == PageLangs::UNLOCALIZED {
        return written.to_string();
    }
    if app.listed(page) {
        let url = app
            .core
            .login_hooks
            .and_then(|login| (login.listed_url)(route_of(path), page.langs, index));
        return url.map_or_else(|| written.to_string(), |url| format!("{url}{rest}"));
    }
    let default = usize::from((hooks.default_locale)().index);
    let chosen = [index, default]
        .into_iter()
        .chain(0..(hooks.count)())
        .find(|i| page.langs.has(*i))
        .unwrap_or(default);
    format!("{}{rest}", url_in_language(hooks, chosen, path))
}

/// The page at `written` in each of the site's languages, for a login flow ([`url_in_page_language`]). A page generated
/// from a list is looked up in the Worker's record when the browser is sent there, as the Gate looks up a visit: the
/// manifest is also made where there is no record (the check of the manifest when the Worker is built).
#[cfg(feature = "locales")]
fn in_languages(app: &App, hooks: &crate::locale::LocaleHooks, written: &str) -> InLanguages {
    let url = |text: &str| {
        crate::LocalUrl::new(text).expect("a URL of the site with a language's prefix")
    };
    let (path, rest) = without_query(written);
    match app.find(route_of(path)) {
        Some((page, _)) if app.listed(page) => InLanguages::Listed {
            path: route_of(path).to_string(),
            rest: rest.to_string(),
            langs: page.langs,
            written: url(written),
        },
        _ => InLanguages::Each(
            (0..(hooks.count)())
                .map(|index| url(&url_in_page_language(app, hooks, written, index)))
                .collect(),
        ),
    }
}

/// A path as a route: without a `/` at its end, except `/` itself (a list can write a URL as a folder: `/posts/a/`)
#[cfg(feature = "locales")]
fn route_of(path: &str) -> &str {
    match path.strip_suffix('/') {
        Some(route) if !route.is_empty() => route,
        _ => path,
    }
}

/// A URL of the site as its path and what follows it (`?…` and `#…`, or nothing)
#[cfg(feature = "locales")]
fn without_query(url: &str) -> (&str, &str) {
    url.split_at(url.find(['?', '#']).unwrap_or(url.len()))
}

/// The manifest of a site with the language type `L`, as the entry points take it: [`cached_app`] (also for the classes
/// of `hermet::websocket_classes!`) and the render program call it, once for a manifest. A site does not.
///
/// The manifest is complete here: on a site without languages, a page whose template writes `{hermet:lang}` or
/// `{hermet:dir}` stops it, before any page is rendered (`App::page` cannot tell, since `App::locales` may come after
/// it).
#[doc(hidden)]
pub fn __erase_app<L: SiteLocale>(app: App<L>) -> App {
    #[cfg(feature = "locales")]
    if !L::LOCALIZED {
        refuse_language_without_languages(&app.core.pages);
    }
    #[cfg(feature = "locales")]
    refuse_islands_of_other_languages(
        &app.core.pages,
        L::LOCALIZED.then(|| (std::any::TypeId::of::<L>(), std::any::type_name::<L>())),
    );
    #[cfg_attr(not(feature = "locales"), allow(unused_mut))]
    let mut app = App {
        core: app.core,
        _locale: std::marker::PhantomData,
    };
    // Through the function `App::guest_redirect` or `App::email_login` set, once the manifest is complete (a page can
    // be added after the login flow): a site that calls neither has none of this code
    #[cfg(feature = "locales")]
    if let (Some(prepare), Some(hooks)) = (app.core.prepare_login, L::hooks()) {
        prepare(&mut app, hooks);
    }
    app
}

impl<L: SiteLocale> App<L> {
    /// A folder of Markdown files whose pages are generated at build time (static generation), with the function that
    /// puts a page in its template: `.markdown(hermet::markdown!("content/docs").at("/docs/"), pages::doc::page)`.
    ///
    /// Each file is a page: `setup.md` at `/docs/setup/`, `index.md` at `/docs/`. The render program
    /// ([`crate::render_main!`]) reads the folder, converts every file, checks every link to a file or a heading of the
    /// folder, and calls `page` with each page ([`crate::MarkdownPage`]: its title, description and body, and the
    /// folder's list of pages). What `page` returns is written as a page generated with `.prerender()` is.
    ///
    /// On a site with languages ([`App::locales`]), the folder has a folder per language, named with its tag
    /// (`content/docs/en/setup.md`, `content/docs/ja/setup.md`), and each page is at the URL of its language
    /// (`/docs/setup/`, `/ja/docs/setup/`). `page` gets a [`crate::MarkdownPage<L>`] with the page's language.
    ///
    /// The Worker keeps neither the folder nor `page`, nor the templates only `page` uses.
    #[cfg(all(feature = "markdown", not(target_arch = "wasm32")))]
    pub fn markdown<Lc, F, V>(mut self, folder: crate::Markdown<Lc>, page: F) -> Self
    where
        Lc: crate::markdown::MarkdownOf<L>,
        F: Fn(&crate::MarkdownPage<L>) -> V + 'static,
        V: Template + DocumentTemplate,
    {
        #[cfg(feature = "locales")]
        self.core.markdown_at.push(folder.served_at());
        self.core.markdown.push(crate::markdown::MarkdownFolder {
            folder: folder.erase(),
            standard: V::__markdown_standard(),
            render: Box::new(move |p| page(&p.retyped::<L>()).to_html()),
        });
        self
    }

    /// The Worker's build: the pages of a folder of Markdown are generated at build time, so it keeps nothing of them
    /// but where they are served, on a site with languages.
    #[cfg(all(feature = "markdown", target_arch = "wasm32"))]
    pub fn markdown<Lc, F, V>(
        #[allow(unused_mut)] mut self,
        _folder: crate::Markdown<Lc>,
        _page: F,
    ) -> Self
    where
        Lc: crate::markdown::MarkdownOf<L>,
        F: Fn(&crate::MarkdownPage<L>) -> V + 'static,
        V: Template + DocumentTemplate,
    {
        #[cfg(feature = "locales")]
        self.core.markdown_at.push(_folder.served_at());
        self
    }

    /// The site writes its sitemap itself (`Api::get(shared("/sitemap.xml"), …)`, or `public/sitemap.xml`): static
    /// generation writes no `sitemap.xml`. For a site that declares its public origin (`Config::public_origin`, for the
    /// canonical URLs) and whose sitemap also lists pages the Worker renders, which only the site's data knows.
    pub fn own_sitemap(mut self) -> Self {
        self.core.own_sitemap = true;
        self
    }

    /// Declares a D1 the Shared Renderer may read (plan chapter 13, D27): a page's load reads only the D1s declared here, through
    /// `Shared`, and only with a single SELECT. Forms, APIs, Server Islands and the scheduled job use the same D1 through
    /// `bindings().d1(…)`, to read and to write (2026-11-28). A site's one database is usually declared here.
    /// `binding`: a typed constant (`hermet::bindings!()`) or a plain name. A KV or R2 constant does not compile.
    pub fn shared_d1(mut self, binding: impl Into<crate::D1>) -> Self {
        std::rc::Rc::make_mut(&mut self.core.shared)
            .d1
            .push(binding.into().name());
        self
    }

    /// Declares a shared-data KV (plan chapter 13, D27; 2026-11-27). `Shared` can read only the KV declared here, and only read it
    /// (`Shared::kv_text`, `kv_json`, `kv_bytes`, `kv_html`). Forms, APIs, Server Islands and the scheduled job read and write
    /// it through `bindings().kv(…)`. Stops at startup if it is the session KV (`App::sessions`), in either order.
    /// `binding`: a typed constant (`hermet::bindings!()`) or a plain name. A D1 or R2 constant does not compile.
    pub fn shared_kv(mut self, binding: impl Into<crate::Kv>) -> Self {
        std::rc::Rc::make_mut(&mut self.core.shared)
            .kv
            .push(binding.into().name());
        self.check_shared_kv();
        self
    }

    /// The session KV must not be a shared-data KV. Called by both `App::shared_kv` and `App::sessions`
    fn check_shared_kv(&self) {
        if let Some(why) = crate::shared_kv_conflict(
            self.core.sessions.as_ref().map(|s| s.kv),
            &self.core.shared.kv,
        ) {
            panic!("{why}");
        }
    }

    /// The read-only entry point to shared data that the Shared Renderer's loads receive: the same lists as `Bindings::shared`
    fn shared(&self, env: &Env) -> Shared {
        Shared::of(env, &self.core.shared)
    }

    /// The paths of the pages that are generated at build time and are still in the Worker: each was given to `Page::at`
    /// as a `PageBody`, which holds its `load` behind a pointer, so `.prerender()` cannot leave it out. The page works;
    /// the Worker is larger by code nothing calls. The render program warns for each ([`crate::render_main!`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn generated_pages_kept(&self) -> Vec<String> {
        self.core
            .pages
            .iter()
            .filter(|page| page.generated_kept)
            .map(|page| page.pattern.source())
            .collect()
    }

    /// Writes every page the manifest declares with `.prerender()` or `.prerender_each(paths)` to `out`, at build time,
    /// on the build machine (static generation; called by the site's render program, [`crate::render_main!`]). Returns
    /// how many pages were written.
    ///
    /// For each URL (the page's path, or each one of `paths()`), the page's own `load` is called with the route values of that URL, exactly as the
    /// Shared Renderer would call it, and its result is written as the Shared Renderer and the Gate would send it
    /// (`crate::prerender::write_html`: the same checks, closing tags and headers). Stops at the first problem:
    /// - a URL that does not match its page's path, or that the Gate would answer with another route (a page with a fixed
    ///   segment there, a GET API): the generated file would be served in that route's place,
    ///   since Static Assets answers before the Gate;
    /// - a `load` that returns `None` (a 404) or an error for a URL its own list names;
    /// - a `load` that does not finish at once: nothing can be waited for here (no request, no storage, no timer);
    /// - a `load` that panics (it called the Worker runtime, which is not there: the time, random numbers, `fetch`).
    ///
    /// On a site with languages, each page is written in the language of its URL: `.prerender()` at the URL of each of
    /// the page's languages, and each URL of `.prerender_each(…)` in the language it names. On a site with a prefix on
    /// every language, the languages each URL of a list was written in go to the file static generation names
    /// ([`hermet_syntax::langs_record::ENV`]), which it puts into the Worker for the redirect of a path without a
    /// language. A site without such pages writes no such file.
    ///
    /// With a public origin, a page written in more than one language names the URL of each in its `<head>`
    /// (`<link rel="alternate" hreflang="ja" href="…">`), and the default language's as `x-default` when it was written
    /// in it. Only what is written here is named: a page of another language that the Worker renders is not.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_prerendered(&self, out: &std::path::Path) -> std::result::Result<usize, String> {
        let record = std::env::var_os(hermet_syntax::langs_record::ENV)
            .filter(|file| !file.is_empty())
            .map(std::path::PathBuf::from);
        self.write_prerendered_with(out, record.as_deref())
    }

    /// [`Self::write_prerendered`], with the file to write the record of languages to, when static generation named one.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn write_prerendered_with(
        &self,
        out: &std::path::Path,
        langs_record: Option<&std::path::Path>,
    ) -> std::result::Result<usize, String> {
        use crate::PrerenderUrl;
        #[cfg(not(feature = "locales"))]
        let _ = langs_record;
        let mut written = 0;
        let mut writer = crate::prerender::PrerenderWriter::new(out);
        let origin = crate::prerender::public_address(self.core.generated);
        // The URLs for sitemap.xml: the generated pages whose canonical URL is their own address
        let mut listed: Vec<(String, Option<String>)> = Vec::new();
        // The languages each URL of a list was written in (#302), on a site with a prefix on every language
        #[cfg(feature = "locales")]
        let mut record = std::collections::BTreeMap::<String, u64>::new();
        // On a site whose default language has no prefix: only the URLs of the login flows' `then` in a list go to it
        #[cfg(feature = "locales")]
        let thens = self.listed_thens();
        // Every URL first, checked and with its canonical URL: a page names the other languages it is written in, which are
        // written after it too. Page::canonical is the site's function, and each URL asks it once, so the canonical URL,
        // the languages and the sitemap cannot say different things
        let mut planned = Vec::new();
        for page in &self.core.pages {
            let Some(prerender) = page.prerender else {
                continue;
            };
            let at = page.pattern.source();
            // How the manifest named the URL, for the messages below
            let (paths, named, to_do) = match prerender {
                Prerender::ThisPath => (
                    self.urls_of_path(page, &at),
                    "is generated at this URL with .prerender()",
                    "Change one of the paths",
                ),
                Prerender::Each(paths) => (
                    paths().into_iter().map(PrerenderUrl::from).collect(),
                    "lists this URL in .prerender_each(…)",
                    "Take the URL out of the list, or change one of the paths",
                ),
                Prerender::EachDated(paths) => (
                    paths(),
                    "lists this URL in .prerender_each_dated(…)",
                    "Take the URL out of the list, or change one of the paths",
                ),
            };
            for PrerenderUrl { path, modified } in paths {
                // Checked for every URL, also one the sitemap leaves out: a wrong date should not wait for the day the page is listed
                if let Some(date) = &modified {
                    hermet_syntax::sitemap_lastmod(date).map_err(|why| {
                        format!("{path}: the page at {at} {named} with .modified(…), and {why}")
                    })?;
                }
                // On a site with languages, the URL's language and the URL without it, which is what the page's path is
                // matched with. A page marked .unlocalized() is at its path, in the default language
                #[cfg(feature = "locales")]
                let (language, without) = match self.core.locales {
                    Some(hooks) if page.langs != PageLangs::UNLOCALIZED => {
                        let (index, without) = language_of_url(hooks, &path).map_err(|why| {
                            format!("{path}: the page at {at} {named}, and {why}")
                        })?;
                        if !page.langs.has(index) {
                            let tag = (hooks.locale_at)(index).tag;
                            return Err(format!("{path}: the page at {at} {named}, and the page is not in {tag} (.only_in(…)). Take the URL out of the list, or add {tag} to the page's languages"));
                        }
                        (Some((hooks.locale_at)(index)), without)
                    }
                    // In no language: a URL at a language's path would be answered by Static Assets before that
                    // language's page. The declaration of the route was checked, a value of a {param} was not
                    Some(hooks) => {
                        if let Some(why) = generated_at_language_path(hooks, &path) {
                            return Err(format!(
                                "{path}: the page at {at} {named}, and {why}. {to_do}"
                            ));
                        }
                        (Some((hooks.default_locale)()), path.as_str())
                    }
                    None => (None, path.as_str()),
                };
                #[cfg(not(feature = "locales"))]
                let without = path.as_str();
                // A URL with a trailing / is the page's path served as a folder (guide/a/index.html); the route has none
                let route = match without {
                    "" => "/",
                    _ if without.len() > 1 => without.strip_suffix('/').unwrap_or(without),
                    _ => without,
                };
                let Some(params) = page.pattern.matches(route) else {
                    return Err(format!(
                        "{path}: the page at {at} {named}, and it does not match the page's path"
                    ));
                };
                // The route the Gate would choose for this URL must be this page (Pattern::beats: a fixed segment wins)
                if let Some((kind, pattern)) = self.get_owner(route, Some(page)) {
                    return Err(format!("{path}: the page at {at} {named}, and {kind} at {pattern} answers it. The generated file would be served in its place (Static Assets answers before the Gate). {to_do}"));
                }
                let canonical = page.canonical_url(origin.as_deref(), &path, &params);
                let own = origin
                    .as_deref()
                    .map(|origin| format!("{origin}{path}"))
                    .filter(|own| canonical.as_deref() == Some(own));
                #[cfg(feature = "locales")]
                let (route, without) = (route.to_string(), without.to_string());
                planned.push(PlannedPage {
                    page,
                    named,
                    params,
                    canonical,
                    own,
                    modified,
                    #[cfg(feature = "locales")]
                    language,
                    #[cfg(feature = "locales")]
                    route,
                    #[cfg(feature = "locales")]
                    without,
                    path,
                });
            }
        }
        #[cfg(feature = "locales")]
        let alternates = alternates_of(&planned);
        for planned in planned {
            let PlannedPage {
                page,
                named,
                params,
                canonical,
                own,
                modified,
                path,
                ..
            } = planned;
            #[cfg(feature = "locales")]
            let (language, route, without) = (planned.language, planned.route, planned.without);
            let at = page.pattern.source();
            if let Some(own) = own {
                listed.push((own, modified));
            }
            let shared = Shared {
                env: None,
                names: self.core.shared.clone(),
            };
            // A load that reaches the Worker runtime (there is none here) panics in a stub: reported with the URL, not as a bare panic
            let render = || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // On a site with languages, the page is written in the URL's language, as the Shared Renderer would
                    // render it at that URL: its load reads the language and the URL, and its template writes them
                    #[cfg(feature = "locales")]
                    if let (Some(hooks), Some(language)) = (self.core.locales, language) {
                        let mut args = Some((shared, params));
                        let mut finished = None;
                        (hooks.with_page)(language, &path, &mut || {
                            if let Some((shared, params)) = args.take() {
                                finished = crate::prerender::finished((page.body.load)(
                                    shared, params, None,
                                ));
                            }
                        });
                        return finished;
                    }
                    crate::prerender::finished((page.body.load)(shared, params, None))
                }))
            };
            // With a record of {hermet:lang-field} written where no language is known (a site without languages
            // whose load renders a part with the field): the page would have a form that sends no language
            #[cfg(feature = "locales")]
            let (load, field_refused) = crate::locale::watched(render);
            #[cfg(not(feature = "locales"))]
            let load = render();
            let html = match load {
                Err(panic) => return Err(format!("{path}: the load of the page at {at} panicked: {}. A page generated at build time can use only what is deployed with the code: there is no Worker runtime here (the time, random numbers, fetch, storage)", crate::prerender::panic_text(&panic))),
                Ok(None) => return Err(format!("{path}: the load of the page at {at} did not finish at once. A page generated at build time can use only what is deployed with the code: it cannot wait for a request, storage or a timer")),
                Ok(Some(Err(e))) => return Err(format!("{path}: the load of the page at {at} failed: {e}")),
                Ok(Some(Ok(None))) => return Err(format!("{path}: the load of the page at {at} returned None (a 404), and the page {named}")),
                Ok(Some(Ok(Some(page)))) => page.0.into_html(),
            };
            #[cfg(feature = "locales")]
            if field_refused {
                return Err(format!(
                    "{path}: the page at {at}: {}",
                    crate::locale::FIELD_WITHOUT_LANGUAGE
                ));
            }
            #[cfg(feature = "locales")]
            let links = match (self.core.locales, alternates.get(&route)) {
                (Some(hooks), Some(urls)) => alternate_links(hooks, urls, canonical.as_deref()),
                _ => Vec::new(),
            };
            #[cfg(not(feature = "locales"))]
            let links = Vec::new();
            writer.write_html_in_languages(
                self.core.generated,
                &[],
                &path,
                &html,
                canonical.as_deref(),
                &links,
            )?;
            #[cfg(feature = "locales")]
            if let (true, Some(language)) = (
                self.in_record(page) || (self.listed(page) && thens.contains(&route.as_str())),
                language,
            ) {
                *record.entry(without).or_default() |= 1_u64 << language.index;
            }
            written += 1;
        }
        // The languages of the site, as a folder of Markdown has them: a folder per language
        #[cfg(all(feature = "markdown", feature = "locales"))]
        let languages: Option<Vec<crate::markdown::FolderLanguage>> =
            self.core.locales.map(|hooks| {
                let default = usize::from((hooks.default_locale)().index);
                (0..(hooks.count)())
                    .map(|index| {
                        let locale = (hooks.locale_at)(index);
                        crate::markdown::FolderLanguage {
                            index,
                            tag: locale.tag,
                            dir: locale.dir,
                            prefix: (hooks.prefix_at)(index),
                            default: index == default,
                        }
                    })
                    .collect()
            });
        #[cfg(all(feature = "markdown", not(feature = "locales")))]
        let languages: Option<Vec<crate::markdown::FolderLanguage>> = None;
        // The pages of the folders of Markdown, in each folder's order
        #[cfg(feature = "markdown")]
        let mut site_cache = crate::markdown::SiteScanCache::default();
        #[cfg(feature = "markdown")]
        for folder in &self.core.markdown {
            let read = crate::markdown::read_with_cache(
                &folder.folder,
                folder.standard,
                languages.as_deref(),
                &mut site_cache,
            )?;
            for warning in &read.warnings {
                eprintln!("{warning}");
            }
            // A folder with CSS or JS of its own: its pages get another <head> and another policy than the rest of the site
            // (script: the folder's JS when it is for elements, which the pages without them lose)
            let own = read.css.is_some() || read.script.is_some();
            let (generated, script) = match own {
                true => crate::prerender::with_folder(
                    self.core.generated,
                    read.css.as_deref(),
                    read.script.as_ref(),
                )
                .map_err(|why| format!("the pages of {}: {why}", folder.folder.shown()))?,
                false => (self.core.generated, None),
            };
            let head = own.then_some(generated.head);
            for page in &read.pages {
                let path = page.url();
                // The Gate looks a path up without its language: so is the page's route
                let bare = page.path();
                let route = if bare.len() > 1 {
                    bare.strip_suffix('/').unwrap_or(bare)
                } else {
                    bare
                };
                #[cfg(feature = "locales")]
                if let Some(why) = self
                    .core
                    .locales
                    .and_then(|hooks| generated_at_language_path(hooks, bare))
                {
                    return Err(format!("{path}: a page of the Markdown of {} ({}), and {why}. Rename the folder or the file", folder.folder.shown(), page.entry().source()));
                }
                if let Some((kind, pattern)) = self.get_owner(route, None) {
                    return Err(format!("{path}: a page of the Markdown of {} ({}), and {kind} at {pattern} answers it. The generated file would be served in its place (Static Assets answers before the Gate). Rename the file, or change one of the paths", folder.folder.shown(), page.entry().source()));
                }
                let canonical = origin.as_deref().map(|origin| format!("{origin}{path}"));
                // The template writes {hermet:head} as it renders, and the written page is checked against the same head
                let render_page = || {
                    crate::with_head(head, || {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            (folder.render)(page)
                        }))
                    })
                };
                // On a site with languages, the page is written in the language of its folder, as a page above is in the
                // language of its URL
                let render = || {
                    #[cfg(feature = "locales")]
                    if let (Some(hooks), Some(language)) = (self.core.locales, page.language()) {
                        let mut html = None;
                        (hooks.with_page)((hooks.locale_at)(language.index), path, &mut || {
                            html = Some(render_page())
                        });
                        return html.expect("with_page calls the function");
                    }
                    render_page()
                };
                // With a record of {hermet:lang-field} written where no language is known, as for a page above: the
                // pages of a folder of Markdown on a site without languages are in no language
                #[cfg(feature = "locales")]
                let (html, field_refused) = crate::locale::watched(render);
                #[cfg(not(feature = "locales"))]
                let html = render();
                let html = html.map_err(|panic| {
                    format!(
                        "{path}: the function given to App::markdown for {} panicked: {}",
                        folder.folder.shown(),
                        crate::prerender::panic_text(&panic)
                    )
                })?;
                #[cfg(feature = "locales")]
                if field_refused {
                    return Err(format!(
                        "{path}: a page of the Markdown of {} ({}): {}",
                        folder.folder.shown(),
                        page.entry().source(),
                        crate::locale::FIELD_WITHOUT_LANGUAGE
                    ));
                }
                // The languages the folder has the page in
                #[cfg(feature = "locales")]
                let urls: Vec<(usize, String)> = match origin.as_deref() {
                    Some(origin) => page
                        .urls()
                        .iter()
                        .enumerate()
                        .filter_map(|(index, url)| {
                            Some((index, format!("{origin}{}", url.as_deref()?)))
                        })
                        .collect(),
                    None => Vec::new(),
                };
                #[cfg(feature = "locales")]
                let links = self.core.locales.map_or_else(Vec::new, |hooks| {
                    alternate_links(hooks, &urls, canonical.as_deref())
                });
                #[cfg(not(feature = "locales"))]
                let links = Vec::new();
                crate::with_head(head, || {
                    writer.write_html_in_languages(
                        generated,
                        script.as_slice(),
                        path,
                        &html,
                        canonical.as_deref(),
                        &links,
                    )
                })
                .map_err(|why| {
                    format!(
                        "{why} (the page of {}/{})",
                        folder.folder.shown(),
                        page.entry().source()
                    )
                })?;
                if let Some(canonical) = canonical {
                    listed.push((canonical, None));
                }
                // On a site with a prefix on every language, its path without a language is redirected to a language
                // the folder has the page in
                #[cfg(feature = "locales")]
                if let (Some(language), true) = (page.language(), self.prefix_on_every_language()) {
                    *record.entry(bare.to_string()).or_default() |= 1_u64 << language.index;
                }
                written += 1;
            }
        }
        writer.finish()?;
        #[cfg(feature = "locales")]
        self.write_langs_record(&record, !thens.is_empty(), langs_record)?;
        // sitemap.xml is a generated file too: a route written at /sitemap.xml would be replaced by it without a word.
        // Only a route written exactly there is a second sitemap. A route with a {param} that also accepts the path
        // (/{slug}) is not: the generated file answers its own URL, as a file in public/ does (fixed_file_refusal)
        let Some(origin) = origin.filter(|_| !self.core.own_sitemap && !listed.is_empty()) else {
            return Ok(written);
        };
        if let Some((kind, pattern)) = self.get_route_at("/sitemap.xml") {
            return Err(format!("/sitemap.xml: the site declares its public origin, so static generation writes sitemap.xml, and {kind} at {pattern} answers that URL. The generated file would be served in its place (Static Assets answers before the Gate). Keep one: take the route out, or say that the site writes its sitemap itself with App::own_sitemap()"));
        }
        let files = crate::prerender::sitemap_files(&origin, &listed)?;
        self.sitemap_parts_routed(&files)?;
        crate::prerender::write_sitemap_files(out, &files)?;
        Ok(written)
    }

    /// With more URLs than one sitemap file holds, the files the index names (`sitemap-1.xml`, …) are generated files
    /// too: `Err` for a route written exactly at the URL of one of `files`, as for `/sitemap.xml`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn sitemap_parts_routed(
        &self,
        files: &[(String, String)],
    ) -> std::result::Result<(), String> {
        let last = files.last().map_or("", |(name, _)| name.as_str());
        for (name, _) in files
            .iter()
            .filter(|(name, _)| hermet_syntax::is_sitemap_part(name))
        {
            if let Some((kind, pattern)) = self.get_route_at(&format!("/{name}")) {
                return Err(format!("/{name}: the site declares its public origin and has more URLs than one sitemap file holds, so static generation writes sitemap.xml as a sitemap index and the files it names, sitemap-1.xml to {last}, and {kind} at {pattern} answers /{name}. The generated file would be served in its place (Static Assets answers before the Gate). Keep one: take the route out, or say that the site writes its sitemap itself with App::own_sitemap()"));
            }
        }
        Ok(())
    }

    /// The URLs of a page generated at its own path (`.prerender()`): the path in each of the page's languages on a site
    /// with languages (`/about`, `/ja/about`), else the path.
    #[cfg(not(target_arch = "wasm32"))]
    fn urls_of_path(&self, page: &Page, at: &str) -> Vec<crate::PrerenderUrl> {
        #[cfg(feature = "locales")]
        if let Some(hooks) = self
            .core
            .locales
            .filter(|_| page.langs != PageLangs::UNLOCALIZED)
        {
            return (0..(hooks.count)())
                .filter(|index| page.langs.has(*index))
                .map(|index| crate::PrerenderUrl::new(url_in_language(hooks, index, at)))
                .collect();
        }
        let _ = page;
        vec![crate::PrerenderUrl::new(at)]
    }

    /// Whether the languages each URL of this page was written in go to the record (#302): a page generated from a
    /// list, in languages, on a site with a prefix on every language. Its path without a language is redirected only
    /// to a language its URL was written in.
    #[cfg(feature = "locales")]
    fn in_record(&self, page: &Page) -> bool {
        self.listed(page) && self.prefix_on_every_language()
    }

    /// The pages rendered in the Worker, for [`hermet_syntax::MANIFEST_CHECK_PAGES_HEADER`]. A path that is not ASCII is
    /// left out: no request has one, and a header cannot hold it.
    fn rendered_pages(&self) -> String {
        let mut list = String::new();
        for page in self
            .core
            .pages
            .iter()
            .filter(|page| page.prerender.is_none())
        {
            let path = page.pattern.source();
            if !path.is_ascii() || path.contains(' ') {
                continue;
            }
            #[cfg(feature = "locales")]
            if let Some(hooks) = self
                .core
                .locales
                .filter(|_| page.langs != PageLangs::UNLOCALIZED)
            {
                for index in (0..(hooks.count)()).filter(|index| page.langs.has(*index)) {
                    list.push_str(&url_in_language(hooks, index, &path));
                    list.push(' ');
                }
                continue;
            }
            list.push_str(&path);
            list.push(' ');
        }
        list.truncate(list.trim_end().len());
        list
    }

    /// What else the manifest has at a path, for [`hermet_syntax::MANIFEST_CHECK_ENDPOINTS_HEADER`]. None of it is in a
    /// language: such a path is as it is written.
    pub(crate) fn endpoints(&self) -> String {
        let core = &self.core;
        let mut list = String::new();
        let mut add = |method: &str, path: &str| {
            if path.is_ascii() && !path.contains(' ') {
                for part in [if list.is_empty() { "" } else { " " }, method, ":", path] {
                    list.push_str(part);
                }
            }
        };
        core.apis.iter().for_each(|api| {
            add(
                if api.is_get() { "GET" } else { "POST" },
                &api.pattern.source(),
            )
        });
        core.cached
            .iter()
            .map(|api| &api.pattern)
            .chain(core.logged_in.iter().map(|api| &api.pattern))
            .for_each(|pattern| add("GET", &pattern.source()));
        core.forms
            .iter()
            .map(|form| &form.pattern)
            .chain(core.services.iter().map(|service| &service.pattern))
            .for_each(|pattern| add("POST", &pattern.source()));
        if let Some(hooks) = core.websocket_hooks {
            (hooks.paths)(core.websockets)
                .iter()
                .for_each(|path| add("GET", path));
        }
        list
    }

    /// Whether the site has languages and a prefix on every one of them (on the default one too)
    #[cfg(feature = "locales")]
    fn prefix_on_every_language(&self) -> bool {
        self.core.locales.is_some_and(|hooks| {
            (hooks.prefix_at)(usize::from((hooks.default_locale)().index)).is_some()
        })
    }

    /// Whether this page is generated from a list in languages: each of its URLs is in the languages the list wrote it in
    #[cfg(feature = "locales")]
    fn listed(&self, page: &Page) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let listed = matches!(
            page.prerender,
            Some(Prerender::Each(_) | Prerender::EachDated(_))
        );
        #[cfg(target_arch = "wasm32")]
        let listed = matches!(page.prerender, Some(Prerender::Each(_)));
        listed && page.langs != PageLangs::UNLOCALIZED
    }

    /// The paths of the login flows' `then` that are pages generated from a list, as routes (without a `/` at their
    /// end). Their languages go to the record on any site with languages: the browser is sent to the language the URL
    /// was written in, not to a 404.
    #[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
    fn listed_thens(&self) -> Vec<&str> {
        self.core
            .login_urls
            .iter()
            .map(|(_, _, then)| route_of(without_query(then).0))
            .filter(|path| self.find(path).is_some_and(|(page, _)| self.listed(page)))
            .collect()
    }

    /// Writes the record of the languages each URL of a list was written in to `file` (#302), when the site has pages
    /// that need it (or a login flow's `then` in a list: `thens`). Nothing for a site without them, and nothing without
    /// a file (a render program run by hand).
    #[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
    fn write_langs_record(
        &self,
        record: &std::collections::BTreeMap<String, u64>,
        thens: bool,
        file: Option<&std::path::Path>,
    ) -> std::result::Result<(), String> {
        let (Some(hooks), Some(file)) = (self.core.locales, file) else {
            return Ok(());
        };
        // A folder of Markdown on a site with a prefix on every language: the Worker looks its paths up, even when
        // the folder has no page
        #[cfg(feature = "markdown")]
        let folders = !self.core.markdown.is_empty() && self.prefix_on_every_language();
        #[cfg(not(feature = "markdown"))]
        let folders = false;
        if !thens && !folders && !self.core.pages.iter().any(|page| self.in_record(page)) {
            return Ok(());
        }
        let bytes = hermet_syntax::langs_record::write((hooks.count)(), record)?;
        std::fs::write(file, bytes).map_err(|e| {
            format!(
                "cannot write the record of languages to {}: {e}",
                file.display()
            )
        })
    }

    /// The GET route the Gate would choose for `route`, as (what it is, its path), unless it is `own` (the page being
    /// generated). A generated file at that URL would be served in the route's place.
    #[cfg(not(target_arch = "wasm32"))]
    fn get_owner(&self, route: &str, own: Option<&Page>) -> Option<(&'static str, String)> {
        match self.find_get(route) {
            Some((GetRoute::Page(chosen), _))
                if own.is_some_and(|own| std::ptr::eq(chosen, own)) =>
            {
                None
            }
            Some((GetRoute::Page(chosen), _)) => Some(("the page", chosen.pattern.source())),
            Some((GetRoute::Cached(a), _)) => Some(("the GET API", a.pattern.source())),
            Some((GetRoute::LoggedIn(a), _)) => Some(("the GET API", a.pattern.source())),
            None => None,
        }
        .or_else(|| {
            self.core
                .get_api_trie
                .lookup(route)
                .map(|(index, _)| ("the GET API", self.core.apis[index].pattern.source()))
        })
    }

    /// The GET route written exactly at `path` (no `{param}`), as (what it is, its path).
    #[cfg(not(target_arch = "wasm32"))]
    fn get_route_at(&self, path: &str) -> Option<(&'static str, String)> {
        let pages = self.core.pages.iter().map(|p| ("the page", &p.pattern));
        let cached = self.core.cached.iter().map(|a| ("the GET API", &a.pattern));
        let logged_in = self
            .core
            .logged_in
            .iter()
            .map(|a| ("the GET API", &a.pattern));
        let apis = self
            .core
            .apis
            .iter()
            .filter(|a| a.is_get())
            .map(|a| ("the GET API", &a.pattern));
        pages
            .chain(cached)
            .chain(logged_in)
            .chain(apis)
            .find(|(_, pattern)| pattern.is_path(path))
            .map(|(kind, pattern)| (kind, pattern.source()))
    }

    /// Declares the R2 location that files the same for everyone (a `File` at `shared(…)`) may read: a bucket (binding name) and a key prefix.
    /// The public entry point does not read keys outside the declared location (500, with the reason in the log). A prefix of `""` means the whole bucket.
    /// Put members-only files outside the declared location (added 2026-11-20 after review. As with `shared_d1` for D1, the boundary between shared and personal
    /// is set by configuration. Before, if a handler forgot the key prefix, members-only files ended up in the public cache).
    pub fn shared_r2(mut self, binding: impl Into<crate::R2>, prefix: &'static str) -> Self {
        self.core.shared_r2.push((binding.into().name(), prefix));
        self
    }

    /// How long to wait for a Server Island (plan 8.1). Default 5 seconds. If the result does not come back within this time after the Gate
    /// starts processing that Island, the Island is cut off and the same "Could not load." as on failure is shown in its place (the log says it timed out).
    /// Other Islands and the rest of the page arrive as usual. When the Shared Renderer itself is slow, the failure text also arrives after the Shared Renderer.
    /// Even after the cut-off, calls and writes that Island already made may still complete (they cannot be cancelled).
    pub fn island_timeout(mut self, timeout: std::time::Duration) -> Self {
        assert!(
            !timeout.is_zero(),
            "island_timeout must not be 0 (every Island would time out)"
        );
        self.core.island_timeout = timeout;
        self
    }

    /// The purge queue (plan 7.4, D38). Names the D1 that holds it. Create the `PURGE_QUEUE_SCHEMA` table in that D1 beforehand.
    /// When a handler's purge is refused by the limit, it goes into the queue, and the scheduled job (`hermet::scheduled`) purges it.
    pub fn purge_queue(mut self, d1: impl Into<crate::D1>) -> Self {
        self.core.purge_queue = Some(d1.into().name());
        self
    }

    /// The site's scheduled job (plan D31): importing data from outside, and the like.
    pub fn cron<F, Fut>(mut self, job: F) -> Self
    where
        F: Fn(context::Cron) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.core.cron = Some(Box::new(move |ctx| Box::pin(job(ctx))));
        self
    }

    /// The consumer of a queue the site receives from (Cloudflare Queues): `app.consumer(bindings::NOTIFY, jobs::notify)`
    /// with `async fn notify(ctx: context::Queue, job: Notify) -> Result<(), Retry>`.
    ///
    /// `consumer` is the constant the build writes for `triggers::queue(NOTIFY)` of `cloudflare.rs`
    /// (`hermet::bindings!`), and carries the type of the queue's messages: a handler that takes another type does not
    /// compile. The handler is called once per message, with the message read as that type (`serde::Deserialize`, from
    /// the JSON `QueueSender::send` wrote). `Ok(())` finishes the message; `Err` has
    /// Cloudflare deliver it again (see `Retry`), and the other messages of the same batch are not affected.
    ///
    /// Messages in a batch are handled one after another, in order (within-batch concurrency of 1). For independent
    /// messages whose async I/O can safely overlap within a batch, use [`App::consumer_concurrent`].
    ///
    /// A message can be delivered more than once, also after it was handled: write the handler so that running it
    /// twice for one message does no harm (record what was done, in the same D1 `batch` as the work).
    ///
    /// The handler is a function, or a closure that captures nothing (anything else does not compile): what a
    /// consumer works with comes from [`context::Queue`].
    ///
    /// The site's `#[event(queue)]` hands the batches to `hermet::queue`, which calls the consumers of the `App` it is
    /// given and no other. Stops at startup if a consumer is registered twice.
    pub fn consumer<T, Fut>(
        self,
        consumer: crate::Consumer<T>,
        handle: fn(context::Queue, T) -> Fut,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + 'static,
        Fut: Future<Output = std::result::Result<(), Retry>> + 'static,
    {
        self.register_consumer(consumer, DEFAULT_QUEUE_BATCH_CONCURRENCY, handle)
    }

    /// Like [`App::consumer`], but handles up to `concurrency` messages of the same batch concurrently.
    ///
    /// This is distinct from `triggers::queue(…).max_concurrency(n)` in `cloudflare.rs`: Cloudflare's
    /// `max_concurrency` limits how many **batches** the Worker handles at the same moment, whereas this setting
    /// controls how many **messages within one batch** Hermet runs at once. Even when `max_concurrency(1)` is set on
    /// the queue trigger, `consumer_concurrent` with `concurrency > 1` starts multiple handlers in the same batch and
    /// may finish them out of order.
    ///
    /// Only opt in when messages are independent and safe to reorder (for example, not when two messages in the same
    /// batch update the same row and the earlier one could finish later and overwrite the newer value). Cloudflare
    /// Workers allows at most 6 concurrent open subrequests per invocation, so 6 (or fewer if each handler makes
    /// multiple concurrent subrequests) is the practical upper bound for I/O-bound consumers.
    ///
    /// Stops at startup if `concurrency` is 0 or if the consumer is registered twice.
    pub fn consumer_concurrent<T, Fut>(
        self,
        consumer: crate::Consumer<T>,
        concurrency: usize,
        handle: fn(context::Queue, T) -> Fut,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + 'static,
        Fut: Future<Output = std::result::Result<(), Retry>> + 'static,
    {
        assert!(
            concurrency >= 1,
            "App::consumer_concurrent: concurrency must be at least 1"
        );
        self.register_consumer(consumer, concurrency, handle)
    }

    fn register_consumer<T, Fut>(
        mut self,
        consumer: crate::Consumer<T>,
        concurrency: usize,
        handle: fn(context::Queue, T) -> Fut,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + 'static,
        Fut: Future<Output = std::result::Result<(), Retry>> + 'static,
    {
        // The handler is a function pointer, so it carries nothing of this `App`: one entry serves every `App` that
        // registers it with the same concurrency. (A closure that captures would be a different handler in each `App`;
        // it does not compile here.) The pointer's type is part of what names it: two functions of different types
        // never share an entry
        let handler = (
            std::any::TypeId::of::<fn(context::Queue, T) -> Fut>(),
            handle as usize,
        );
        self.core.consumers = CONSUMERS.with(|all| {
            let mut all = all.borrow_mut();
            let mut set = match self.core.consumers {
                0 => Vec::new(),
                id => all.sets[id as usize - 1].clone(),
            };
            assert!(!set.iter().any(|&i| all.entries[i].name == consumer.name()), "App::consumer: the consumer {} is registered twice", consumer.name());
            let same = |e: &Registered| e.handler == handler && e.name == consumer.name() && e.queue == consumer.queue() && e.concurrency == concurrency;
            let entry = match all.entries.iter().position(same) {
                Some(entry) => entry,
                None => {
                    let call: ConsumerFn = std::rc::Rc::new(move |ctx, text: &str| match serde_json::from_str::<T>(text) {
                        Ok(job) => Box::pin(handle(ctx, job)) as Boxed<std::result::Result<(), Retry>>,
                        Err(e) => {
                            // serde's message can quote a value of the message: only where it stopped goes to the log
                            let why = format!("the message does not fit the consumer's type ({:?} at column {} of its JSON)", e.classify(), e.column());
                            Box::pin(async move { Err(Retry(why)) })
                        }
                    });
                    all.entries.push(Registered { name: consumer.name(), queue: consumer.queue(), handler, concurrency, call });
                    all.entries.len() - 1
                }
            };
            set.push(entry);
            let known = all.sets.iter().position(|s| *s == set);
            let at = known.unwrap_or_else(|| {
                all.sets.push(set);
                all.sets.len() - 1
            });
            at as u32 + 1
        });
        self
    }

    /// Receives email: `app.incoming_email(inbox::receive)` with
    /// `async fn receive(ctx: context::IncomingEmail, message: ForwardableEmailMessage) -> Result<(), Retry>`.
    ///
    /// The one handler gets every message that Cloudflare delivers to this Worker. Which addresses those are is set at
    /// Cloudflare, in the routing rules of Email Routing, and `message.to()` says which of them a message was sent to.
    ///
    /// `message` is the type of workers-rs as it is: `from()` and `to()` of the envelope, `headers()`, `raw_size()`, and
    /// the whole message as a stream (`raw_byte_stream()`), which can be read once. What the handler does with it:
    ///
    /// - `Ok(())` accepts it.
    /// - `Err` ([`Retry`]) is a temporary failure: the sender's server may send the message again.
    /// - `message.set_reject("why")` and then `Ok(())` rejects it for good. The sender is told the reason.
    ///
    /// The same message can arrive again, also after it was accepted, and anyone can send one with any sender's address
    /// written on it: write the handler so that a second run does no harm, and take `from()` as input, not as proof.
    ///
    /// ```no_run
    /// use hermet::{context, App, Retry, R2};
    /// use worker::{FixedLengthStream, ForwardableEmailMessage};
    ///
    /// const INBOX: R2 = R2::binding("INBOX");
    ///
    /// async fn receive(ctx: context::IncomingEmail, message: ForwardableEmailMessage) -> Result<(), Retry> {
    ///     if message.to() != "inbox@example.com" {
    ///         message.set_reject("There is no such address here");
    ///         return Ok(());
    ///     }
    ///     // The stream goes to R2 as it arrives: the Worker never holds the whole message
    ///     let raw = FixedLengthStream::wrap(message.raw_byte_stream(), message.raw_size() as u64);
    ///     ctx.bindings().r2(INBOX)?.put(format!("{}.eml", worker::Date::now().as_millis()), raw).execute().await?;
    ///     Ok(())
    /// }
    ///
    /// fn add(app: App) -> App {
    ///     app.incoming_email(receive)
    /// }
    /// ```
    ///
    /// The handler is a function, or a closure that captures nothing, as a queue's consumer is. The site's
    /// `#[event(email)]` hands each message to `hermet::incoming_email`. Stops at startup if a second handler is given.
    pub fn incoming_email<Fut>(
        mut self,
        handle: fn(context::IncomingEmail, worker::ForwardableEmailMessage) -> Fut,
    ) -> Self
    where
        Fut: Future<Output = std::result::Result<(), Retry>> + 'static,
    {
        assert!(self.core.incoming_email.is_none(), "App::incoming_email: one handler gets every message (message.to() is the address it was sent to), and a second one was given");
        let handler = (
            std::any::TypeId::of::<
                fn(context::IncomingEmail, worker::ForwardableEmailMessage) -> Fut,
            >(),
            handle as usize,
        );
        self.core.incoming_email = Some(INCOMING_EMAIL.with(|all| {
            let mut all = all.borrow_mut();
            if let Some((_, known)) = all.iter().find(|(known, _)| *known == handler) {
                return *known;
            }
            // Kept for as long as the isolate lives, once per handler of the site
            let call: &'static IncomingEmailFn = Box::leak(Box::new(move |ctx, message| {
                Box::pin(handle(ctx, message)) as Boxed<std::result::Result<(), Retry>>
            }));
            all.push((handler, call));
            call
        }));
        self
    }

    pub(crate) fn bindings(&self, env: &Env) -> Bindings {
        let webhook_secrets = self
            .core
            .services
            .iter()
            .flat_map(|s| s.secrets.iter().copied())
            .collect();
        Bindings {
            env: env.clone(),
            shared: self.core.shared.clone(),
            sessions_kv: self.core.sessions.as_ref().map(|s| s.kv),
            webhook_secrets: std::rc::Rc::new(webhook_secrets),
            login_secrets: std::rc::Rc::new(self.core.login_secrets.clone()),
            websockets: self.core.websockets,
        }
    }

    /// The paths of this site's pages with their kind, in the site's language type (#317). Taken once, and used for each
    /// page given as a closure: `Page::at(routes.shared("/products"), |ctx| async move { … })`.
    ///
    /// ```
    /// # mod pages { pub struct View; hermet::template!(View, "testdata/html/Terms.html"); }
    /// # use pages::View;
    /// use hermet::{App, Cache, Generated, Page};
    /// pub fn app(generated: &'static Generated) -> App {
    ///     let site = App::new(generated);
    ///     let routes = site.routes();
    ///     site.page(
    ///         Page::at(routes.shared("/products"), |ctx| async move {
    ///             let _ = ctx.shared();
    ///             Ok(View)
    ///         })
    ///         .cache(Cache::Ttl(300)),
    ///     )
    ///     .page(Page::at(routes.bundled("/about"), |_ctx| async { Ok(View) }).until_deploy())
    /// }
    /// ```
    ///
    /// On a site with languages, take it after [`App::locales`], written with the type (`.locales::<Lang>()`): `ctx` then
    /// has `locale()` and `url()`, and no page names the type. With `routes()`, adding languages requires no changes to
    /// closure parameter types. Pages are available in every declared language by default: `.only_in(…)` and
    /// `.unlocalized()`, after the cache, control language availability per route.
    ///
    /// On a site without languages it is the same as [`shared`], [`bundled`], [`per_member`] and [`per_member_bundled`].
    ///
    /// On a site with languages, `routes.form("/contact")` is the path of a form given as a closure that reads the language
    /// ([`Routes::form`]).
    pub fn routes(&self) -> Routes<L> {
        Routes {
            _locale: std::marker::PhantomData,
        }
    }

    /// Adds a page. Stops at startup if a page with the same shape already exists (including one that differs only in `{param}` names), or if it is under a path Hermet uses
    /// (`/assets/`, `/static/`, `/__hermet/`) (plan chapter 14). So does a page that chose something it cannot have:
    /// `.prerender()` or `.keep_across_deploys(…)` with what runs per request (see each), or a `load` marked
    /// `#[hermet::build_time]` on a page that is not generated at build time.
    ///
    /// On a site with languages ([`App::locales`]), a page is in every language unless it says otherwise
    /// (`.only_in(…)`, `.unlocalized()`). A page whose `load` reads a language of another type, or one marked
    /// `.unlocalized()` on a site without languages, does not compile.
    pub fn page<Lc: crate::locale::PageOf<L>>(mut self, page: Page<Lc>) -> Self {
        let page: Page = page.retyped();
        self.check_get("page", &page.pattern);
        #[cfg(feature = "locales")]
        if let Some(hooks) = L::hooks() {
            refuse_page_in_languages(hooks, &page, &self.core.fixed_files);
        }
        if let Some(prerender) = page.prerender {
            if matches!(prerender, Prerender::ThisPath) && page.pattern.has_params() {
                panic!(
                    "{}",
                    crate::prerender::prerender_needs_list(&page.pattern.source())
                );
            }
            if let Some(why) = crate::prerender_refusal(
                &page.pattern.source(),
                page.body.islands.len(),
                page.only_for.is_some(),
                page.access.is_some(),
                page.body.per_member,
                page.redirect.is_some(),
            ) {
                panic!("{why}");
            }
        }
        if page.build_time && page.prerender.is_none() {
            panic!(
                "{}",
                crate::prerender::build_time_on_request(&page.pattern.source())
            );
        }
        if page.kept.is_some() {
            if let Some(why) = crate::cache::keep_across_deploys_refusal(
                &page.pattern.source(),
                page.cache,
                page.only_for.is_some() || page.body.per_member,
                page.access.is_some(),
                page.prerender.is_some(),
            ) {
                panic!("{why}");
            }
        }
        self.guarded(page.access.as_ref());
        let index = self.core.pages.len();
        self.core
            .get_trie
            .insert(&page.pattern, GetIndex::Page(index).encode());
        self.core.pages.push(page);
        self
    }

    /// Adds a WebSocket route:
    /// `app.websocket(hermet::websocket_route!(routes::CHAT, "/rooms/{room}/ws", room).message(on_message))`
    /// ([`websocket_route!`](crate::websocket_route), which is also how the build learns of the route).
    ///
    /// The Gate answers a handshake at the route's URL: it checks that the handshake comes from a page of the site
    /// itself (an `Origin` that is the site's; anything else gets 403), calls the route's function, and passes the
    /// connection to the object of the room the function chose. A request to the URL that is no handshake gets 426.
    ///
    /// The routes run on two Durable Object classes of Hermet's, which the mode declares in `cloudflare.rs`
    /// (`.websockets(WebSockets::Enabled)`) and the site's `lib.rs` writes with `hermet::websocket_classes!(…)`. In a
    /// mode whose routes are stopped (`WebSockets::DisabledKeepData`) a handshake gets 503.
    ///
    /// Stops at startup if something that answers GET (a page, a GET API, a file) or another WebSocket route has
    /// the same shape, whichever of the two the manifest registers first, or if a route with the same ID is there
    /// already.
    pub fn websocket<B, H, S>(mut self, route: crate::WebSocketAt<B, H, S>) -> Self
    where
        B: serde::de::DeserializeOwned + 'static,
        H: serde::de::DeserializeOwned + 'static,
        S: 'static,
    {
        self.check_get("WebSocket route", route.pattern());
        let pattern = route.pattern().clone();
        let (routes, entry, hooks) = crate::websocket::register(self.core.websockets, route);
        self.core.websocket_trie.insert(&pattern, entry);
        (self.core.websockets, self.core.websocket_hooks) = (routes, Some(hooks));
        self
    }

    fn get_index_pattern(&self, index: GetIndex) -> &Pattern {
        match index {
            GetIndex::Page(i) => &self.core.pages[i].pattern,
            GetIndex::Cached(i) => &self.core.cached[i].pattern,
            GetIndex::LoggedIn(i) => &self.core.logged_in[i].pattern,
        }
    }

    fn post_index_pattern(&self, index: PostIndex) -> &Pattern {
        match index {
            PostIndex::Service(i) => &self.core.services[i].pattern,
            PostIndex::Form(i) => &self.core.forms[i].pattern,
            PostIndex::Api(i) => &self.core.apis[i].pattern,
        }
    }

    /// The checks of a route that answers GET (a page, a GET API, a file), against the others that do and against
    /// the WebSocket routes: a WebSocket route is asked for with GET as well.
    ///
    /// Not inlined: written into each registration of a manifest, the checks made the Wasm of a site with many pages
    /// larger by kilobytes (measured on `examples/counter`, 2026-12-12).
    #[inline(never)]
    fn check_get(&self, kind: &str, pattern: &Pattern) {
        check_reserved(kind, pattern);
        if let Some(same) = self.core.get_trie.find_same_shape(pattern) {
            panic!("{kind} path {} has the same shape as {}, declared earlier (the later one would never be selected)", pattern.source(), self.get_index_pattern(GetIndex::decode(same)).source());
        }
        if let Some(same) = self.core.get_api_trie.find_same_shape(pattern) {
            panic!("{kind} path {} has the same shape as {}, declared earlier (the later one would never be selected)", pattern.source(), self.core.apis[same].pattern.source());
        }
        check_fixed_file(kind, pattern, &self.core.fixed_files);
        #[cfg(feature = "locales")]
        if let Some(hooks) = L::hooks() {
            refuse_language_path(hooks, kind, pattern);
        }
        if let Some(hooks) = self.core.websocket_hooks {
            (hooks.refuse_same_shape)(&self.core.websocket_trie, kind, pattern);
        }
    }

    /// The checks of a route that accepts POST (a form, a POST API, a webhook, a program API), against the others
    /// that do, and indexing into `post_trie`. Not inlined to keep Wasm size small across manifest registrations.
    #[inline(never)]
    fn check_post(&mut self, kind: &str, pattern: &Pattern, index: PostIndex) {
        check_reserved(kind, pattern);
        if let Some(same) = self.core.post_trie.find_same_shape(pattern) {
            panic!("{kind} path {} has the same shape as {}, declared earlier (the later one would never be selected)", pattern.source(), self.post_index_pattern(PostIndex::decode(same)).source());
        }
        check_fixed_file(kind, pattern, &self.core.fixed_files);
        #[cfg(feature = "locales")]
        if let Some(hooks) = L::hooks() {
            refuse_language_path(hooks, kind, pattern);
        }
        self.core.post_trie.insert(pattern, index.encode());
    }

    /// The pattern of the GET API, page or file that answers GET for `path`, if there is one.
    pub(crate) fn get_pattern_for(&self, path: &str) -> Option<&Pattern> {
        if let Some((index, _)) = self.core.get_api_trie.lookup(path) {
            return Some(&self.core.apis[index].pattern);
        }
        Some(match self.find_get(path)?.0 {
            GetRoute::Page(p) => &p.pattern,
            GetRoute::Cached(a) => &a.pattern,
            GetRoute::LoggedIn(a) => &a.pattern,
        })
    }

    /// Adds a form. Forms and POST APIs are both POST, so it stops at startup if a form or POST API already exists at the same path.
    ///
    /// A form whose handler takes `context::Form<Lang>` ([`Form::at`]) is added to the site of that `Lang`.
    pub fn form<Lc>(self, form: Form<Lc>) -> Self
    where
        L: TakesForm<Lc>,
    {
        self.add_form(form)
    }

    /// [`App::form`] for a form Hermet made, whose language type its own bound has checked (`App::email_login`).
    fn add_form<Lc>(mut self, form: Form<Lc>) -> Self {
        let index = PostIndex::Form(self.core.forms.len());
        self.check_post("form", &form.route.pattern, index);
        self.guarded(form.route.access.as_ref());
        self.core.forms.push(form.route);
        self
    }

    /// Adds an API. A POST API stops at startup if a form or POST API already exists at the same path.
    /// A GET API stops if a page or GET API with the same shape already exists (one GET API and one POST API can share a path).
    pub fn api(self, api: impl IntoApi) -> Self {
        api.add_to(self)
    }

    /// Not a way to write it: [`App::api`] takes a text or a file too ([`Download`]).
    #[doc(hidden)]
    pub fn download<D: DownloadIsApiGet>(self, _download: D) -> Self {
        unreachable!("no type is DownloadIsApiGet")
    }

    fn add_api(mut self, api: Api) -> Self {
        let index = self.core.apis.len();
        if api.is_get() {
            self.check_get("GET API", &api.pattern);
            self.core.get_api_trie.insert(&api.pattern, index);
        } else {
            self.check_post("API", &api.pattern, PostIndex::Api(index));
        }
        if let ApiHandle::Post(_, Caller::Access(guard)) = &api.handle {
            self.guarded(Some(guard));
        }
        self.core.apis.push(api);
        self
    }

    /// Sessions (plan 7.3, D9). On every request the Gate reads KV by the cookie ID and builds an `Option<Session>`.
    /// Guests without a cookie are not read. If omitted, everyone is a guest.
    pub fn sessions(mut self, sessions: Sessions) -> Self {
        self.core.sessions = Some(std::rc::Rc::new(sessions));
        self.check_shared_kv();
        self
    }

    fn session_ctl(
        &self,
        env: &Env,
        id: Option<std::rc::Rc<CookieId>>,
        current: Option<Session>,
    ) -> SessionCtl {
        SessionCtl {
            decision_ms: now_ms(),
            unchecked_key: None,
            cfg: self.core.sessions.clone(),
            env: env.clone(),
            cookie: id,
            websockets: self.core.websocket_hooks,
            current,
            revoked: Default::default(),
            started: Default::default(),
            cookie_retired: Default::default(),
            #[cfg(feature = "test-faults")]
            marker_fault: Default::default(),
        }
    }

    /// The member types the manifest declares (`Sessions::members`).
    pub(crate) fn declared_members(&self) -> Vec<Member> {
        self.core
            .sessions
            .as_ref()
            .map(|sessions| sessions.members.clone())
            .unwrap_or_default()
    }

    /// The login page. When a guest comes to an `only_for` page, they are sent here with a 302 (with the original page in `next`).
    /// If omitted, 401 is returned (fail closed).
    ///
    /// Only a path without a query or `#` is allowed (Hermet appends `?next=` later). The same checks as `LocalUrl` apply.
    ///
    /// The path is kept in the form the Gate gives every page's path (`page_path`: no trailing `/`, one spelling of
    /// `%xx`), whatever form it is written in here. A request reaches the login page under that form only (the Gate
    /// redirects the others to it), so "is this the login page" is a comparison with it. Kept as written, `/login/`
    /// never equalled the `/login` of a request: on the login page itself an Island's `deps.login_url()` was a link
    /// to that same page, `/login/?next=/login` (2026-12-01).
    pub fn guest_redirect(mut self, path: &str) -> Self {
        assert!(crate::access::login_path_ok(path), "the login page must be a same-site path (starting with /, without a query or #): {path:?}");
        self.core.login = Some(
            Url::local(&crate::page_path(path)).expect("a path that passed the LocalUrl check"),
        );
        #[cfg(feature = "locales")]
        {
            self.core.prepare_login = Some(login_in_languages);
            self.core.login_hooks = L::login_hooks();
            self.core.make_login = Some(|app, hooks, locale, login| {
                let index = locale.map_or(usize::from((hooks.default_locale)().index), |locale| {
                    usize::from(locale.index)
                });
                let listed: fn(&str, PageLangs, usize) -> Option<String> = app
                    .core
                    .login_hooks
                    .map_or(|_, _, _| None, |login| login.listed_url);
                match &app.core.guest_login_urls {
                    Some(urls) => Url::local(urls.at(index, listed).as_str()),
                    None => Url::local(&url_in_page_language(app, hooks, login.as_str(), index)),
                }
            });
        }
        self
    }

    /// The earlier name of [`App::guest_redirect`]. It does the same.
    #[deprecated(note = "renamed to App::guest_redirect, which does the same")]
    pub fn login(self, path: &str) -> Self {
        self.guest_redirect(path)
    }

    /// Logging in with a one-time code sent by email ([`EmailLogin`]): a set of routes. Adds the flow's two pages and
    /// the form behind each; they are pages and forms like any other (the Origin check, the limits at the entrance),
    /// and Hermet runs the forms. Stops at startup when a part of the declaration is missing, or when a route is
    /// already at one of the two paths.
    ///
    /// A flow with both pages is taken:
    ///
    /// ```
    /// fn add(app: hermet::App, flow: hermet::EmailLogin<hermet::WithPage, hermet::WithPage>) -> hermet::App {
    ///     app.email_login(flow)
    /// }
    /// ```
    ///
    /// A flow without one of them does not compile:
    ///
    /// ```compile_fail,E0308
    /// fn add(app: hermet::App, flow: hermet::EmailLogin<hermet::WithPage, hermet::NoPage>) -> hermet::App {
    ///     app.email_login(flow)
    /// }
    /// ```
    ///
    /// On a site with languages, a flow declared `.with_locale::<Lang>()` keeps the visitor in the language of the page
    /// they log in from ([`EmailLogin::with_locale`]). A flow without it is in the site's default language from the
    /// first form on: the page shown again for an address or a code, the email, the code page the browser is sent to,
    /// and the page of `then` are those of the default language, whatever the language of the page the form was on. The
    /// login page itself is shown in the language of its URL (`/ja/login`), as any page, and a guest is sent to it in
    /// the language of the page they opened (`App::guest_redirect`), so a visitor can see the first page in Japanese and
    /// the next ones in English. On a site with languages, a path given to `then` is one without a language (`/account`,
    /// not `/ja/account`), with or without `with_locale`: the manifest stops otherwise.
    pub fn email_login<Lc: LoginOf<L>>(mut self, flow: EmailLogin<WithPage, WithPage, Lc>) -> Self {
        let missing: Vec<&str> = [
            ("secret", flow.secret.is_none()),
            ("from_var", flow.from_var.is_none()),
            ("message", flow.message.is_none()),
            ("member", flow.member.is_none()),
            ("then", flow.then.is_none()),
        ]
        .into_iter()
        .filter_map(|(name, missing)| missing.then_some(name))
        .collect();
        assert!(
            missing.is_empty(),
            "App::email_login: the EmailLogin has no {}",
            missing.join(", ")
        );
        assert!(flow.send_limits.is_none() || !flow.limits.is_empty(), "EmailLogin::send_limits also needs an entrance limit on both forms (EmailLogin::limit)");
        let (ask_page, ask_refused) = flow.ask.expect("the type says ask was called");
        let (code_page, code_refused) = flow.code.expect("the type says code was called");
        let (ask_path, code_path) = (ask_page.pattern.source(), code_page.pattern.source());
        let secret = flow.secret.expect("checked above");
        self.core.login_secrets.push(secret);
        if !self.core.login_dbs.contains(&flow.db) {
            self.core.login_dbs.push(flow.db);
        }
        let run = std::rc::Rc::new(LoginFlow::<Lc> {
            db: flow.db,
            mail: flow.mail,
            secret,
            from_var: flow.from_var.expect("checked above"),
            ask_page: ask_refused,
            code_page: code_refused,
            code_path: crate::LocalUrl::new(&code_path).unwrap_or_else(|| {
                panic!("EmailLogin::code: the page's path cannot be redirected to: {code_path:?}")
            }),
            message: flow.message.expect("checked above"),
            member: flow.member.expect("checked above"),
            then: flow.then.expect("checked above"),
            minutes: flow.minutes,
            send_limits: flow.send_limits,
            #[cfg(feature = "locales")]
            urls: Default::default(),
        });
        #[cfg(feature = "locales")]
        {
            self.core.login_urls.push((
                run.urls.clone(),
                run.code_path.as_str().to_string(),
                run.then.as_str().to_string(),
            ));
            self.core.prepare_login = Some(login_in_languages);
            self.core.login_hooks = L::login_hooks();
        }
        let (asks, checks) = (run.clone(), run);
        let mut ask = Form::at(&ask_path, move |ctx: context::Form<Lc>, form| {
            login_ask(asks.clone(), ctx.deps, ctx.locale, form)
        });
        let mut check = Form::at(&code_path, move |ctx: context::Form<Lc>, form| {
            login_check(checks.clone(), ctx.deps, ctx.locale, form)
        });
        ask.route.access = ask_page
            .access
            .as_ref()
            .map(|guard| AccessGuard::new(guard.app));
        check.route.access = code_page
            .access
            .as_ref()
            .map(|guard| AccessGuard::new(guard.app));
        for limit in flow.limits {
            ask = ask.limit(limit);
            check = check.limit(limit);
        }
        self.page(ask_page)
            .add_form(ask)
            .page(code_page)
            .add_form(check)
    }

    /// Picks the one page or GET API with a kind on its path (`shared(…)`, `logged_in(…)`, …) that answers GET for `path`. The one whose fixed segment comes first wins,
    /// regardless of registration order or kind (`RouteTrie::lookup`, matching `crate::best_match`). The Gate and the Shared Renderer both go through here.
    fn find_get(&self, path: &str) -> Option<(GetRoute<'_>, RouteParams)> {
        #[cfg(all(test, feature = "locales"))]
        FIND_GET_CALLS.with(|n| n.set(n.get() + 1));
        let (index, params) = self.core.get_trie.lookup(path)?;
        let route = match GetIndex::decode(index) {
            GetIndex::Page(i) => GetRoute::Page(&self.core.pages[i]),
            GetIndex::Cached(i) => GetRoute::Cached(&self.core.cached[i]),
            GetIndex::LoggedIn(i) => GetRoute::LoggedIn(&self.core.logged_in[i]),
        };
        Some((route, params))
    }

    fn find(&self, path: &str) -> Option<(&Page, RouteParams)> {
        match self.find_get(path)? {
            (GetRoute::Page(page), params) => Some((page, params)),
            _ => None,
        }
    }

    fn add_cached_api(mut self, api: CachedApi) -> Self {
        self.check_get("GET API", &api.pattern);
        let index = self.core.cached.len();
        self.core
            .get_trie
            .insert(&api.pattern, GetIndex::Cached(index).encode());
        self.core.cached.push(api);
        self
    }

    /// Notes the application of a guard, when a page, a form or an API with one is added.
    fn guarded(&mut self, guard: Option<&AccessGuard>) {
        if let Some(guard) = guard {
            (guard.name)(guard.app, &mut self.core.access_apps);
        }
    }

    fn add_logged_in_api(mut self, api: LoggedInApi) -> Self {
        self.check_get("GET API", &api.pattern);
        self.guarded(api.access.as_ref());
        let index = self.core.logged_in.len();
        self.core
            .get_trie
            .insert(&api.pattern, GetIndex::LoggedIn(index).encode());
        self.core.logged_in.push(api);
        self
    }

    /// Adds a webhook entry point. Stops at startup if a POST entry point (form, POST API, webhook) has the same path.
    pub fn webhook(mut self, webhook: Webhook) -> Self {
        let index = PostIndex::Service(self.core.services.len());
        self.check_post("Webhook", &webhook.pattern, index);
        self.add_service(webhook.into_route())
    }

    /// Adds a POST API for programs ([`crate::ProgramApi`]). Stops at startup if a POST entry point has the same path.
    pub fn program_api(mut self, api: crate::ProgramApi) -> Self {
        let index = PostIndex::Service(self.core.services.len());
        self.check_post("Program API", &api.pattern, index);
        self.add_service(api.into_route())
    }

    fn add_service(mut self, route: ServiceRoute) -> Self {
        self.core.services.push(route);
        self
    }

    /// The consumer this `App` registered for a queue: the consumer's name, what names its handler, its within-batch
    /// concurrency, and the handler.
    fn consumer_of(
        &self,
        queue: &str,
    ) -> Option<(&'static str, (std::any::TypeId, usize), usize, ConsumerFn)> {
        let set = self.core.consumers.checked_sub(1)? as usize;
        CONSUMERS.with(|all| {
            let all = all.borrow();
            all.sets[set]
                .iter()
                .map(|&i| &all.entries[i])
                .find(|e| e.queue == queue)
                .map(|e| (e.name, e.handler, e.concurrency, e.call.clone()))
        })
    }

    /// Paths of entry points that answer POST (forms, POST APIs, webhooks, program APIs). Only one per shape.
    #[cfg(feature = "locales")]
    fn post_routes(&self) -> impl Iterator<Item = &Pattern> {
        self.core
            .forms
            .iter()
            .map(|f| &f.pattern)
            .chain(
                self.core
                    .apis
                    .iter()
                    .filter(|a| !a.is_get())
                    .map(|a| &a.pattern),
            )
            .chain(self.core.services.iter().map(|s| &s.pattern))
    }

    /// Paths of entry points that answer GET (pages, GET APIs). Only one per shape.
    #[cfg(feature = "locales")]
    fn get_routes(&self) -> impl Iterator<Item = &Pattern> {
        self.core
            .pages
            .iter()
            .map(|p| &p.pattern)
            .chain(
                self.core
                    .apis
                    .iter()
                    .filter(|a| a.is_get())
                    .map(|a| &a.pattern),
            )
            .chain(self.core.cached.iter().map(|a| &a.pattern))
            .chain(self.core.logged_in.iter().map(|a| &a.pattern))
    }

    /// Whether the path has a route that answers GET and one that accepts POST (to build the 405 `Allow`).
    fn allow_for(&self, path: &str) -> &'static str {
        let get = self.find_get(path).is_some() || self.core.get_api_trie.lookup(path).is_some();
        let post = self.core.post_trie.lookup(path).is_some();
        crate::allow_header(get, post)
    }
}

#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
mod incoming_headers {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    use worker::Headers;

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    thread_local! {
        /// Holds cloned `worker::Headers` handles for in-flight `Incoming` values on
        /// guaranteed single-threaded `wasm32` targets (without `atomics`). This preserves
        /// `Incoming: Send + Sync` (via `Arc` + `OnceLock`) without storing `!Send`/`!Sync`
        /// JS handles in `IncomingInner`, while deferring JS/WASM header iteration until
        /// first `header()` / `cookie()` / `ip()` lookup.
        static TABLE: RefCell<Vec<(u64, Headers)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) struct HeaderStorage {
        id: u64,
        loaded: OnceLock<Vec<(String, String)>>,
    }

    impl HeaderStorage {
        pub(super) fn from_worker(headers: &Headers) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            TABLE.with(|slot| slot.borrow_mut().push((id, headers.clone())));
            Self {
                id,
                loaded: OnceLock::new(),
            }
        }

        pub(super) fn get(&self) -> &[(String, String)] {
            self.loaded.get_or_init(|| {
                take(self.id)
                    .map(|headers| headers.entries().collect())
                    .unwrap_or_default()
            })
        }
    }

    impl Drop for HeaderStorage {
        fn drop(&mut self) {
            if self.loaded.get().is_none() {
                let _ = take(self.id);
            }
        }
    }

    fn take(id: u64) -> Option<Headers> {
        TABLE
            .try_with(|slot| {
                let mut entries = slot.borrow_mut();
                let pos = entries.iter().position(|(entry_id, _)| *entry_id == id)?;
                Some(entries.swap_remove(pos).1)
            })
            .ok()
            .flatten()
    }
}

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
mod incoming_headers {
    use worker::Headers;

    /// Transferable owned header snapshot for multi-threaded targets (including `wasm32`
    /// with `atomics`). Storing owned pairs directly inside `Arc<IncomingInner>` keeps
    /// `Incoming: Send + Sync` genuinely thread-independent even when first accessed or
    /// dropped on another thread.
    pub(super) struct HeaderStorage {
        headers: Vec<(String, String)>,
    }

    impl HeaderStorage {
        pub(super) fn from_worker(headers: &Headers) -> Self {
            Self::from_snapshot(headers.entries().collect())
        }

        pub(super) fn from_snapshot(headers: Vec<(String, String)>) -> Self {
            Self { headers }
        }

        pub(super) fn get(&self) -> &[(String, String)] {
            &self.headers
        }
    }
}

struct IncomingInner {
    method: String,
    path: String,
    query: Option<String>,
    headers: incoming_headers::HeaderStorage,
    country: Option<String>,
}

/// The request middleware can read (plan 5.6). Read-only; there is no way to change it.
/// It does not hold the destination (which page), Member, or User. The App decides those.
#[derive(Clone)]
pub struct Incoming {
    inner: std::sync::Arc<IncomingInner>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Incoming>();
};

impl Incoming {
    /// `url` is the request's, without the base path ([`site_url`]).
    fn from(req: &Request, url: &worker::Url) -> Self {
        Incoming {
            inner: std::sync::Arc::new(IncomingInner {
                method: req.inner().method(),
                path: url.path().to_string(),
                query: url.query().map(str::to_string),
                headers: incoming_headers::HeaderStorage::from_worker(req.headers()),
                country: req.cf().and_then(|cf| cf.country()),
            }),
        }
    }

    #[cfg(all(
        test,
        not(all(target_arch = "wasm32", not(target_feature = "atomics")))
    ))]
    fn from_snapshot(
        method: impl Into<String>,
        path: impl Into<String>,
        query: Option<String>,
        headers: Vec<(String, String)>,
        country: Option<String>,
    ) -> Self {
        Incoming {
            inner: std::sync::Arc::new(IncomingInner {
                method: method.into(),
                path: path.into(),
                query,
                headers: incoming_headers::HeaderStorage::from_snapshot(headers),
                country,
            }),
        }
    }

    pub fn method(&self) -> &str {
        &self.inner.method
    }

    pub fn path(&self) -> &str {
        &self.inner.path
    }

    pub fn query(&self) -> Option<&str> {
        self.inner.query.as_deref()
    }

    /// A header value (names are compared case-insensitively).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.inner
            .headers
            .get()
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie").and_then(|h| cookie_value(h, name))
    }

    /// The connecting IP (cf-connecting-ip, set by Cloudflare).
    pub fn ip(&self) -> Option<&str> {
        self.header("cf-connecting-ip")
    }

    /// The country (ISO 3166-1, 2 letters). Can be None in local wrangler dev.
    pub fn country(&self) -> Option<&str> {
        self.inner.country.as_deref()
    }
}

impl From<crate::HeaderRefused> for Error {
    fn from(e: crate::HeaderRefused) -> Self {
        Error::RustError(e.to_string())
    }
}

type BeforeFn = Box<dyn Fn(Incoming, Bindings) -> Boxed<Result<Flow>>>;
type AfterFn = Box<dyn Fn(Incoming) -> Boxed<Result<ExtraHeaders>>>;

/// Middleware (plan 5.6). Runs first in the Gate, before the App. A site works without it.
/// It can only stop or redirect (request side) and add headers (response side). There is no way to produce a body (HTML).
#[derive(Default)]
pub struct Middleware {
    before: Vec<BeforeFn>,
    after: Vec<AfterFn>,
}

impl Middleware {
    pub fn new() -> Self {
        Self::default()
    }

    /// Request side. Runs in the order written; returning anything other than `Flow::Next` stops there (the App is not entered).
    pub fn before<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Incoming, Bindings) -> Fut + 'static,
        Fut: Future<Output = Result<Flow>> + 'static,
    {
        self.before
            .push(Box::new(move |req, env| Box::pin(f(req, env))));
        self
    }

    /// Response side. It does not receive the response itself; it returns headers to add. Runs when the start of the Shared Renderer arrives.
    pub fn after<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(Incoming) -> Fut + 'static,
        Fut: Future<Output = Result<ExtraHeaders>> + 'static,
    {
        self.after.push(Box::new(move |req| Box::pin(f(req))));
        self
    }
}

/// The response to middleware's `Flow::Redirect` (plan 5.6).
///
/// - GET and HEAD: 302
/// - Other methods on browser navigation (form submission; `Sec-Fetch-Mode: navigate`): 303 (the destination is opened with GET)
/// - Everything else (`fetch()`, APIs, webhooks, etc.): 503 without a redirect. `fetch()` follows 302 automatically and would receive the destination's HTML
///   as a 200, and an external sender would think it was delivered and not retry. This clearly reports that the write did not go through
fn middleware_redirect(incoming: &Incoming, to: &str) -> Result<Response> {
    let method = incoming.method();
    let status = if method == "GET" || method == "HEAD" {
        302
    } else if incoming.header("sec-fetch-mode") == Some("navigate") {
        303
    } else {
        console_warn!(
            "{} {}: middleware redirect is not followed for this request; 503",
            method,
            incoming.path()
        );
        return plain(503, "Service Unavailable");
    };
    let headers = write_headers()?;
    set_location(&headers, to)?;
    Ok(Response::empty()?.with_status(status).with_headers(headers))
}

thread_local! {
    static APP_CACHE: std::cell::OnceCell<(usize, std::rc::Rc<App>)> = const { std::cell::OnceCell::new() };
    static APP_CACHE_EXTRA: std::cell::RefCell<Vec<(usize, std::rc::Rc<App>)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MIDDLEWARE_CACHE: std::cell::OnceCell<(usize, std::rc::Rc<Middleware>)> = const { std::cell::OnceCell::new() };
    static MIDDLEWARE_CACHE_EXTRA: std::cell::RefCell<Vec<(usize, std::rc::Rc<Middleware>)>> = const { std::cell::RefCell::new(Vec::new()) };
    #[cfg(all(test, feature = "locales"))]
    static FIND_GET_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, feature = "locales"))]
fn take_find_get_calls() -> usize {
    FIND_GET_CALLS.with(|n| n.replace(0))
}

/// Builds the site's [`App`] once per Worker isolate and reuses the cached `Rc<App>` on every request.
///
/// Keyed by `build` so that `gate`, `gate_with`, `shared_renderer`, `scheduled`, `queue` and `incoming_email` all calling
/// `hermet::cached_app!(manifest::app)` (or `hermet::cached_app(manifest::app)`) share the same `Rc<App>`
/// within a single isolate. Route validation panics in `build` run on the first cold-start call.
///
/// A manifest with languages (`fn app() -> App<Lang>`) is taken as well: the entry points need no change for it.
pub fn cached_app<L: SiteLocale>(build: fn() -> App<L>) -> std::rc::Rc<App> {
    let key = build as usize;
    let build = || __erase_app(build());
    APP_CACHE.with(|cell| {
        if let Some((cached_key, app)) = cell.get() {
            if *cached_key == key {
                return std::rc::Rc::clone(app);
            }
        } else {
            let app = std::rc::Rc::new(build());
            let _ = cell.set((key, std::rc::Rc::clone(&app)));
            return app;
        }
        APP_CACHE_EXTRA.with(|extra| {
            if let Some((_, app)) = extra.borrow().iter().find(|(k, _)| *k == key) {
                return std::rc::Rc::clone(app);
            }
            let app = std::rc::Rc::new(build());
            extra.borrow_mut().push((key, std::rc::Rc::clone(&app)));
            app
        })
    })
}

/// Builds the site's [`Middleware`] once per Worker isolate and reuses the cached `Rc<Middleware>` on every request.
pub fn cached_middleware(build: fn() -> Middleware) -> std::rc::Rc<Middleware> {
    let key = build as usize;
    MIDDLEWARE_CACHE.with(|cell| {
        if let Some((cached_key, middleware)) = cell.get() {
            if *cached_key == key {
                return std::rc::Rc::clone(middleware);
            }
        } else {
            let middleware = std::rc::Rc::new(build());
            let _ = cell.set((key, std::rc::Rc::clone(&middleware)));
            return middleware;
        }
        MIDDLEWARE_CACHE_EXTRA.with(|extra| {
            if let Some((_, middleware)) = extra.borrow().iter().find(|(k, _)| *k == key) {
                return std::rc::Rc::clone(middleware);
            }
            let middleware = std::rc::Rc::new(build());
            extra
                .borrow_mut()
                .push((key, std::rc::Rc::clone(&middleware)));
            middleware
        })
    })
}

/// Gate: the default entrypoint. Cache disabled; runs every time (plan 5.2). No middleware.
pub async fn gate(
    app: impl std::borrow::Borrow<App>,
    req: Request,
    env: Env,
    ctx: Context,
) -> Result<Response> {
    match site_url(req.url()?)? {
        Ok(url) => run_app(app.borrow(), req, env, ctx, url, None).await,
        Err(outside) => Ok(outside),
    }
}

/// Gate: goes through middleware, then into the App (plan 5.6).
pub async fn gate_with(
    middleware: impl std::borrow::Borrow<Middleware>,
    app: impl std::borrow::Borrow<App>,
    req: Request,
    env: Env,
    ctx: Context,
) -> Result<Response> {
    gate_with_inner(middleware.borrow(), app.borrow(), req, env, ctx).await
}

async fn gate_with_inner(
    middleware: &Middleware,
    app: &App,
    req: Request,
    env: Env,
    ctx: Context,
) -> Result<Response> {
    let url = match site_url(req.url()?)? {
        Ok(url) => url,
        Err(outside) => return Ok(outside),
    };
    if middleware.before.is_empty() && middleware.after.is_empty() {
        return run_app(app, req, env, ctx, url, None).await;
    }
    let incoming = Incoming::from(&req, &url);
    let mut stopped = None;
    for before in &middleware.before {
        match before(incoming.clone(), app.bindings(&env)).await? {
            Flow::Next => {}
            Flow::Deny(status) => {
                stopped = Some(plain(status.code(), status.message())?);
                break;
            }
            Flow::Redirect(to) => {
                stopped = Some(middleware_redirect(&incoming, to.as_str())?);
                break;
            }
            Flow::RedirectExternal(to) => {
                let response = middleware_redirect(&incoming, to.as_str())?;
                // When returning 303 for a form submission, the CSP form-action applies, so check against the declared origins
                stopped = Some(if response.status_code() == 303 {
                    match crate::http::form_redirect_check(
                        to.as_str(),
                        app.core.generated.form_redirects,
                    ) {
                        Ok(()) => response,
                        Err(origin) => {
                            console_error!("{} {}: middleware redirect to {origin} is not declared in form_redirects; 500", incoming.method(), incoming.path());
                            plain(500, "Internal Server Error")?
                        }
                    }
                } else {
                    response
                });
                break;
            }
        }
    }
    let mut response = match stopped {
        Some(response) => response,
        None => run_app(app, req, env, ctx, url, Some(incoming.method())).await?,
    };
    for after in &middleware.after {
        let extra = after(incoming.clone()).await?;
        for (name, value) in extra.iter() {
            response.headers_mut().append(name, value)?;
        }
    }
    Ok(response)
}

/// Requests to paths Hermet uses. `/assets/…` (Client Island JS) and `/static/…` (public files) are served by Static Assets
/// before the Gate (Client Island JS too since 2026-11-21; plan 9.2). Anything reaching the Gate does not exist (or is not in the current version), so 404
/// (`cache-control: no-store`; no 1-year cache). Anything other than GET and HEAD to `/assets/…` gets 405.
/// `/__hermet/…` is not meant to be called from outside (the Shared Renderer's purge entry is reachable only from the Gate), so 404.
fn reserved(read: bool, path: &str) -> Result<Response> {
    if path.starts_with("/assets/") && !read {
        let res = plain(405, "Method Not Allowed")?;
        res.headers().set("allow", "GET, HEAD")?;
        return Ok(res);
    }
    plain(404, "Not Found")
}

/// The ID of the Worker version this code runs as: Cloudflare's version metadata, read through the binding Hermet's
/// configuration adds to every Worker ([`hermet_syntax::WORKER_VERSION_BINDING`]). `None` when the binding is not there or
/// holds no ID (a Worker deployed with a configuration Hermet did not write).
///
/// The Worker's cache is shared by its versions, so what keeps one deploy's pages from the next is this ID in the props
/// of each Shared Renderer call ([`crate::cache::shared_renderer_props`]). Without it nothing is asked of the Shared Renderer: the caller
/// answers 500, and the Shared Renderer returns nothing that could be cached.
fn worker_version(env: &Env) -> Option<String> {
    let binding = member(env, hermet_syntax::WORKER_VERSION_BINDING)?;
    if binding.is_undefined() || binding.is_null() {
        return None;
    }
    member(&binding, "id")?
        .as_string()
        .filter(|id| !id.is_empty())
}

/// `object[name]`: how Hermet reads the bindings it gives the Worker itself (the version, and the value of the check of
/// the manifest).
#[inline(never)]
fn member(object: &JsValue, name: &str) -> Option<JsValue> {
    worker::js_sys::Reflect::get(object, &JsValue::from(name)).ok()
}

/// 500 from the Gate when the Worker cannot tell its own version (see [`worker_version`]), with the reason in the log.
fn version_missing(path: &str) -> Result<Response> {
    console_error!("{path}: the Worker's version cannot be read (the binding {} is missing): nothing is rendered, since it could not be cached under this deploy; 500. Deploy with the configuration Hermet writes (hermet deploy, or .hermet/wrangler/<mode>.json)", hermet_syntax::WORKER_VERSION_BINDING);
    plain(500, "Internal Server Error")
}

/// The Shared Renderer, called with the props a response is cached under ([`crate::cache::shared_renderer_props`]). Every GET the
/// Gate sends to the Shared Renderer goes through here: a call without props would be shared by every version of the Worker.
///
/// While a deploy spreads, the call can reach the Shared Renderer of another version of the Worker, which refuses it, and
/// Cloudflare can answer the call with an error of its own (Issue #673). Neither has [`SHARED_RENDERER_ANSWERED`]. The
/// response is then rendered here, by the same code with the same input (the path and the props: nothing of the
/// visitor), and is not stored in Workers Cache.
async fn ask_shared_renderer(
    app: &App,
    env: &Env,
    ctx: &Context,
    path: &str,
    props: serde_json::Value,
    range: Option<&str>,
) -> Result<Response> {
    let headers = Headers::new();
    if let Some(range) = range {
        headers.set("range", range)?;
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let req = Request::new_with_init(&format!("{SHARED_RENDERER_ORIGIN}{path}"), &init)?;
    let shared_renderer =
        Fetcher::unchecked_from_js(ctx.exports().get_with_props("SharedRenderer", &props)?);
    let res = shared_renderer.fetch_request(req).await?;
    let status = res.status_code();
    if answered(&res)? {
        return Ok(res);
    }
    // Boxed: this is rare, and every page request would carry the state of the render otherwise
    let res = Box::pin(render_shared(
        app,
        path.to_string(),
        env.clone(),
        Some(props),
    ))
    .await?;
    if !answered(&res)? {
        // This version refuses its own props: not a deploy but a mistake in Hermet, and the refusal is the answer
        console_error!("{path}: this version of the Worker does not accept the props it made for the Shared Renderer; {}", res.status_code());
    } else {
        console_warn!("{path}: the Shared Renderer of this version of the Worker was not reached ({status}), as happens while a deploy spreads; rendered in the Gate, not stored in Workers Cache");
    }
    // The callers stream the body, which only a response that came from JavaScript can do
    Ok(Response::from(worker::web_sys::Response::from(res)))
}

/// Whether and when a page request needs to load the visitor's session from KV.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageSessionNeed {
    /// Session is needed before calling the Shared Renderer (`only_for`, `redirect_with`, or `per_member`).
    BeforeSharedRenderer,
    /// Public GET page with Server Islands: start the Shared Renderer fetch and session lookup concurrently.
    ForIslands,
    /// Public page without Server Islands, or a public HEAD request: skip session KV reads completely.
    None,
}

fn page_session_need(page: &Page, is_head: bool) -> PageSessionNeed {
    if page.only_for.is_some()
        || page.redirect.is_some()
        || page.body.per_member
        || (page.access.is_none() && limits_by_client(&page.limits))
    {
        PageSessionNeed::BeforeSharedRenderer
    } else if !is_head && !page.body.islands.is_empty() {
        PageSessionNeed::ForIslands
    } else {
        PageSessionNeed::None
    }
}

/// Maps a Server Island outcome (`None` = timed out, `Some(res)` = finished) to the HTML to stream, or `None` when the placeholder is kept (`Ok(None)`).
fn island_outcome_html(outcome: Option<Result<Option<String>>>) -> Option<String> {
    match outcome {
        Some(Ok(Some(html))) => Some(html),
        Some(Ok(None)) => None,
        Some(Err(_)) | None => Some(ISLAND_FAILED.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_islands(
    islands: &[Island],
    deps: GetDeps,
    session: Option<Session>,
    params: RouteParams,
    raw_query: Option<&str>,
    lang: crate::locale::IslandLang,
    timeout: std::time::Duration,
    page_scripts: &'static [hermet_syntax::ElementScript<'static>],
    page_styles: &'static [hermet_syntax::PageStyle<'static>],
    t0: u64,
) -> FuturesUnordered<Boxed<Result<Vec<u8>>>> {
    let fragments: FuturesUnordered<Boxed<Result<Vec<u8>>>> = FuturesUnordered::new();
    for island in islands {
        let name = island.name;
        // Made and polled in the page's language: the Island's view writes it ({hermet:lang-field} in a form it shows)
        let fut = crate::locale::island_in(lang, || {
            (island.render)(
                deps.clone(),
                session.clone(),
                params.clone(),
                // Only the names this Island declared, from the page's query (the Shared Renderer gets none of it)
                Query(crate::island_query(
                    if island.query_keys.is_empty() {
                        ""
                    } else {
                        raw_query.unwrap_or("")
                    },
                    island.query_keys,
                )),
                lang,
            )
        });
        fragments.push(Box::pin(async move {
            let started = now_ms().saturating_sub(t0);
            // The time is counted from when the Gate starts processing this Island (plan 8.1). On timeout, the Island's Future is dropped
            let outcome = match futures_util::future::select(fut, Box::pin(worker::Delay::from(timeout))).await {
                futures_util::future::Either::Left((res, _)) => {
                    if let Err(ref e) = res {
                        console_error!("island {name}: {e}");
                    }
                    Some(res)
                }
                futures_util::future::Either::Right(_) => {
                    console_warn!("island {name}: timed out after {} ms (App::island_timeout)", timeout.as_millis());
                    None
                }
            };
            // The Island keeps its placeholder as the Shared Renderer rendered it: nothing is sent for it (the empty result is
            // dropped below, before the body is put together: not a byte is added to the response)
            let Some(html) = island_outcome_html(outcome) else {
                return Ok(Vec::new());
            };
            // Measurement (V12): when this Island started and finished, relative to receiving the request (milliseconds)
            let ended = now_ms().saturating_sub(t0);
            // The JS of a Client Island that names its element (<script for="x-…">) and any scoped template stylesheet
            // whose renamed local classes appear in this fragment go ahead of it: the page's head was written without
            // knowing what this Island would return
            let styles = hermet_syntax::fragment_styles(&html, page_styles);
            let scripts = hermet_syntax::fragment_scripts(&html, page_scripts);
            Ok(format!(
                "{styles}{scripts}<hermet-patch for=\"{name}\" data-ms=\"{started}-{ended}\" hidden>{html}<hermet-end></hermet-end></hermet-patch>\n"
            )
            .into_bytes())
        }));
    }
    fragments
}

/// Fallback patches emitted before `TAIL` when an overlapped session KV read fails on a `200` page.
fn failed_island_patches(
    islands: &[Island],
    page_scripts: &[hermet_syntax::ElementScript],
    page_styles: &[hermet_syntax::PageStyle],
    elapsed: u64,
) -> Vec<Result<Vec<u8>>> {
    let styles = hermet_syntax::fragment_styles(ISLAND_FAILED, page_styles);
    let scripts = hermet_syntax::fragment_scripts(ISLAND_FAILED, page_scripts);
    islands
        .iter()
        .map(|island| {
            Ok(format!(
                "{styles}{scripts}<hermet-patch for=\"{}\" data-ms=\"{elapsed}-{elapsed}\" hidden>{ISLAND_FAILED}<hermet-end></hermet-end></hermet-patch>\n",
                island.name
            )
            .into_bytes())
        })
        .collect()
}

/// How the session lookup duration is reported in the `Server-Timing` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionTiming {
    /// Session lookup completed (or was skipped on a page that does not need one), duration in milliseconds.
    Measured(u64),
    /// Session lookup is still in flight because the Shared Renderer finished first and HTML headers are sent immediately.
    Pending,
}

fn format_server_timing(
    session: SessionTiming,
    shared_renderer_dur: u64,
    shared_renderer_cache: Option<&str>,
) -> String {
    let cache = shared_renderer_cache.unwrap_or("-");
    match session {
        SessionTiming::Measured(dur) => format!("hermet-session;dur={dur}, hermet-shared-renderer;dur={shared_renderer_dur};desc=\"{cache}\""),
        SessionTiming::Pending => format!("hermet-session;desc=\"pending\", hermet-shared-renderer;dur={shared_renderer_dur};desc=\"{cache}\""),
    }
}

type PatchStream = Pin<Box<dyn futures_util::Stream<Item = Result<Vec<u8>>>>>;

/// Internal Shared Renderer -> Gate header carrying the hex bitset of `page_styles` indices already present in the
/// Shared Renderer's `<head>` (never forwarded to browsers by [`page_response_headers`]).
const SHARED_RENDERER_STYLES_HEADER: &str = "x-hermet-styles";

/// Internal Shared Renderer -> Gate header on an answer other than 200 (a 404, or the 500 of a load that failed): it is
/// the site's answer to this call. Without it, such a status is a refusal ([`refused`]), one of a Hermet before this
/// header, or an error Cloudflare made without running the Shared Renderer.
const SHARED_RENDERER_ANSWERED: &str = "x-hermet-shared-renderer-answered";

/// Whether a response to a call of the Shared Renderer is the site's answer ([`SHARED_RENDERER_ANSWERED`]). 206 and 416
/// are the cache's, made from a stored 200.
fn answered(response: &Response) -> Result<bool> {
    Ok(matches!(response.status_code(), 200 | 206 | 416)
        || response.headers().has(SHARED_RENDERER_ANSWERED)?)
}

/// Wraps a stream of Server Island patches so any scoped stylesheet `<link>` already present in the page's `<head>`
/// (from `seen`) or emitted by an earlier fragment is skipped, preserving the `<head>` stylesheet cascade order.
fn dedup_patch_styles(
    patches: PatchStream,
    page_styles: &'static [hermet_syntax::PageStyle<'static>],
    mut seen: Vec<bool>,
) -> PatchStream {
    if page_styles.is_empty() {
        return patches;
    }
    Box::pin(patches.map(move |item| {
        item.map(|bytes| {
            if let Ok(text) = std::str::from_utf8(&bytes) {
                if let Some(deduped) =
                    hermet_syntax::dedup_fragment_styles(text, page_styles, &mut seen)
                {
                    return deduped.into_bytes();
                }
            }
            bytes
        })
    }))
}

/// Drives `second` concurrently while `first` is streaming, buffering ready items from `second`
/// in FIFO order so all items from `first` emit before any item from `second`.
///
/// Until `first` yields its first item, `first` is polled before `second` so an immediately ready
/// first HTML chunk is returned without running synchronous patch work ahead of it.
struct OverlapStream<A, B, T> {
    first: Option<Pin<Box<A>>>,
    second: Option<Pin<Box<B>>>,
    buffered: std::collections::VecDeque<T>,
    first_chunk_emitted: bool,
}

impl<A, B, T> Unpin for OverlapStream<A, B, T> {}

impl<A, B, T> OverlapStream<A, B, T> {
    fn new(first: A, second: B) -> Self {
        Self {
            first: Some(Box::pin(first)),
            second: Some(Box::pin(second)),
            buffered: std::collections::VecDeque::new(),
            first_chunk_emitted: false,
        }
    }

    fn poll_second_into_buffer(&mut self, cx: &mut std::task::Context<'_>)
    where
        B: futures_util::Stream<Item = T>,
    {
        while let Some(second) = self.second.as_mut() {
            match second.as_mut().poll_next(cx) {
                std::task::Poll::Ready(Some(item)) => self.buffered.push_back(item),
                std::task::Poll::Ready(None) => self.second = None,
                std::task::Poll::Pending => break,
            }
        }
    }
}

impl<A, B, T> futures_util::Stream for OverlapStream<A, B, T>
where
    A: futures_util::Stream<Item = T>,
    B: futures_util::Stream<Item = T>,
{
    type Item = T;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.as_mut().get_mut();
        if this.first.is_some() {
            if !this.first_chunk_emitted {
                // Poll `first` before `second` until the first chunk is emitted so an immediately
                // ready HTML chunk is returned without draining patches ahead of it.
                match this
                    .first
                    .as_mut()
                    .expect("first is Some")
                    .as_mut()
                    .poll_next(cx)
                {
                    std::task::Poll::Ready(Some(item)) => {
                        this.first_chunk_emitted = true;
                        return std::task::Poll::Ready(Some(item));
                    }
                    std::task::Poll::Ready(None) => {
                        this.first = None;
                    }
                    std::task::Poll::Pending => {
                        this.poll_second_into_buffer(cx);
                        return std::task::Poll::Pending;
                    }
                }
            } else {
                // Advance `second` while `first` is active, buffering ready items for FIFO emission after `first` EOF.
                this.poll_second_into_buffer(cx);
                match this
                    .first
                    .as_mut()
                    .expect("first is Some")
                    .as_mut()
                    .poll_next(cx)
                {
                    std::task::Poll::Ready(Some(item)) => {
                        return std::task::Poll::Ready(Some(item))
                    }
                    std::task::Poll::Ready(None) => {
                        this.first = None;
                        if let Some(item) = this.buffered.pop_front() {
                            return std::task::Poll::Ready(Some(item));
                        }
                        return if this.second.is_some() {
                            std::task::Poll::Pending
                        } else {
                            std::task::Poll::Ready(None)
                        };
                    }
                    std::task::Poll::Pending => return std::task::Poll::Pending,
                }
            }
        }

        if let Some(item) = this.buffered.pop_front() {
            return std::task::Poll::Ready(Some(item));
        }
        if let Some(second) = this.second.as_mut() {
            match second.as_mut().poll_next(cx) {
                std::task::Poll::Ready(Some(item)) => return std::task::Poll::Ready(Some(item)),
                std::task::Poll::Ready(None) => this.second = None,
                std::task::Poll::Pending => return std::task::Poll::Pending,
            }
        }
        std::task::Poll::Ready(None)
    }
}

/// Result of racing the Shared Renderer fetch against an overlapped session lookup for a public GET page with Server Islands.
struct OverlappedPage<R> {
    session_timing: SessionTiming,
    shared_renderer_dur: u64,
    shared_renderer_res: R,
    patches: PatchStream,
}

#[allow(clippy::too_many_arguments)]
async fn overlap_shared_renderer_and_session<R, RFut, StatusFn, SpawnFn, FailFn, ClockFn>(
    shared_renderer_fut: RFut,
    session_fut: Boxed<Result<Option<Session>>>,
    status_of: StatusFn,
    spawn: SpawnFn,
    on_session_error: FailFn,
    now: ClockFn,
    t0: u64,
    t_session_start: u64,
    t_shared_renderer_start: u64,
) -> Result<OverlappedPage<R>>
where
    RFut: Future<Output = Result<R>>,
    StatusFn: Fn(&R) -> u16,
    SpawnFn: FnOnce(Option<Session>) -> FuturesUnordered<Boxed<Result<Vec<u8>>>> + 'static,
    FailFn: FnOnce(Error, u64) -> Vec<Result<Vec<u8>>> + 'static,
    ClockFn: Fn() -> u64 + 'static,
{
    let shared_renderer_fut = Box::pin(shared_renderer_fut);
    match futures_util::future::select(shared_renderer_fut, session_fut).await {
        futures_util::future::Either::Right((session_res, mut shared_renderer_fut)) => {
            let t_session = now();
            let session_timing = SessionTiming::Measured(t_session.saturating_sub(t_session_start));
            match session_res {
                Ok(session) => {
                    let mut fragments = spawn(session);
                    let mut ready: Vec<Result<Vec<u8>>> = Vec::new();
                    let shared_renderer_res = loop {
                        if fragments.is_empty() {
                            break shared_renderer_fut.await?;
                        }
                        match futures_util::future::select(shared_renderer_fut, fragments.next())
                            .await
                        {
                            futures_util::future::Either::Left((res, _)) => break res?,
                            futures_util::future::Either::Right((fragment, rest)) => {
                                ready.extend(fragment.filter(sends_something));
                                shared_renderer_fut = rest;
                            }
                        }
                    };
                    let t_shared_renderer = now();
                    let patches: PatchStream =
                        if status_of(&shared_renderer_res) == 200 {
                            Box::pin(stream::iter(ready).chain(
                                fragments.filter(|f| std::future::ready(sends_something(f))),
                            ))
                        } else {
                            Box::pin(stream::empty())
                        };
                    Ok(OverlappedPage {
                        session_timing,
                        shared_renderer_dur: t_shared_renderer
                            .saturating_sub(t_shared_renderer_start),
                        shared_renderer_res,
                        patches,
                    })
                }
                Err(e) => {
                    // Preserve the public page regardless of whether KV failed before or after the Shared Renderer finished:
                    // await the Shared Renderer, keep its status, and emit ISLAND_FAILED patches before TAIL only for 200.
                    let shared_renderer_res = shared_renderer_fut.await?;
                    let t_shared_renderer = now();
                    let patches: PatchStream = if status_of(&shared_renderer_res) == 200 {
                        let failed = on_session_error(e, t_session.saturating_sub(t0));
                        Box::pin(stream::iter(failed))
                    } else {
                        Box::pin(stream::empty())
                    };
                    Ok(OverlappedPage {
                        session_timing,
                        shared_renderer_dur: t_shared_renderer
                            .saturating_sub(t_shared_renderer_start),
                        shared_renderer_res,
                        patches,
                    })
                }
            }
        }
        futures_util::future::Either::Left((shared_renderer_res, session_fut)) => {
            let t_shared_renderer = now();
            let shared_renderer_res = shared_renderer_res?;
            let patches: PatchStream = if status_of(&shared_renderer_res) != 200 {
                drop(session_fut);
                Box::pin(stream::empty())
            } else {
                // Cached HTML flushes immediately; once the in-flight session lookup finishes, Islands run and stream patches before TAIL.
                Box::pin(
                    stream::once(async move {
                        match session_fut.await {
                            Ok(session) => {
                                let fragments = spawn(session);
                                futures_util::future::Either::Left(
                                    fragments.filter(|f| std::future::ready(sends_something(f))),
                                )
                            }
                            Err(e) => {
                                let failed = on_session_error(e, now().saturating_sub(t0));
                                futures_util::future::Either::Right(stream::iter(failed))
                            }
                        }
                    })
                    .flatten(),
                )
            };
            Ok(OverlappedPage {
                session_timing: SessionTiming::Pending,
                shared_renderer_dur: t_shared_renderer.saturating_sub(t_shared_renderer_start),
                shared_renderer_res,
                patches,
            })
        }
    }
}

fn page_response_headers(
    app: &App,
    shared_renderer_res: &Response,
    session_timing: SessionTiming,
    shared_renderer_dur: u64,
) -> Result<Headers> {
    let headers = Headers::new();
    headers.set("content-type", "text/html; charset=utf-8")?;
    headers.set("cache-control", "private, no-store")?;
    headers.set("content-security-policy", app.core.generated.csp)?;
    headers.set("x-content-type-options", "nosniff")?;
    headers.set("referrer-policy", "strict-origin-when-cross-origin")?;
    let shared_renderer_cache = shared_renderer_res.headers().get("cf-cache-status")?;
    if let Some(cache) = &shared_renderer_cache {
        headers.set("x-hermet-shared-renderer-cache", cache)?;
    }
    // Time inside the Gate (milliseconds): reading the session, and the arrival of the Shared Renderer response headers. Island times go on hermet-patch in the body
    headers.set(
        "server-timing",
        &format_server_timing(
            session_timing,
            shared_renderer_dur,
            shared_renderer_cache.as_deref(),
        ),
    )?;
    // For inspection: the Cache-Control the Shared Renderer set for Workers Cache (the browser one is reset above)
    if let Some(cc) = shared_renderer_res.headers().get("cache-control")? {
        headers.set("x-hermet-shared-renderer-cache-control", &cc)?;
    }
    Ok(headers)
}

async fn run_app(
    app: &App,
    req: Request,
    env: Env,
    ctx: Context,
    url: worker::Url,
    method: Option<&str>,
) -> Result<Response> {
    // Measurement (Server-Timing; V12): the time the request was received
    let t0 = now_ms();
    // workers-rs maps unknown methods to Method::Get. Dispatch on the original
    // method so unsupported verbs follow the same 405/404 path as PUT.
    let is_read = |method: &str| matches!(method, "GET" | "HEAD");
    let read_method = match method {
        Some(method) => is_read(method),
        None => is_read(&req.inner().method()),
    };
    let path = url.path().to_string();

    // Paths Hermet uses (/assets/…, /__hermet/…) end here. They go to neither page matching nor forms
    // (fixed 2026-11-18 after a review comment. Before, a missing asset matched a page like /{section}/{slug} and ran all the way to the Shared Renderer)
    if crate::reserved_path(&path) {
        return reserved(read_method, &path);
    }
    if !read_method {
        let shared_renderer = Fetcher::unchecked_from_js(ctx.exports().get("SharedRenderer")?);
        return write(app, req, env, shared_renderer, &url, &path, &ctx).await;
    }
    // WebSocket routes (App::websocket): the handshake is the route's own code, which a manifest without a route does not have
    if let Some(hooks) = app.core.websocket_hooks {
        if let Some(answer) = (hooks.answer)(app, &req, &env, &url, &path) {
            return answer.await;
        }
    }
    // GET APIs (fixed paths). Checked before pages. No redirect (308) to the page path form either
    if let Some((index, _)) = app.core.get_api_trie.lookup(&path) {
        let api = &app.core.apis[index];
        if let ApiHandle::Get(handle) = &api.handle {
            return read(app, req, env, &url, &path, handle, api.limits.as_slice()).await;
        }
    }
    // Redirect paths of the same page to one form (plan 7.2). A trailing / and the %xx spelling are distinct in the cache key, so
    // if a page were stored both ways, purge would leave one behind. The normalization is the same function as the Purge::Page tag (page_path)
    let canonical = crate::page_path(&path);
    if canonical != path {
        let mut to = url.clone();
        to.set_path(&public_url(crate::__base_path(), &canonical));
        // Response::redirect cannot change headers, so build it here so that middleware can add headers on the response side
        let headers = write_headers()?;
        headers.set("location", to.as_str())?;
        return Ok(Response::empty()?.with_status(308).with_headers(headers));
    }
    // On a site with languages (App::locales): resolve the route and page locale in one pass, reading Accept-Language
    // lazily only when an unprefixed route on a prefixed-default site needs language negotiation. A site without
    // languages has no hooks and dispatches straight to `App::find_get`.
    // Chosen together across pages and the GET APIs with a kind on their path; the one whose fixed segment comes first wins. The Shared Renderer chooses with the same function
    let mut read_accept = || req.headers().get("accept-language");
    let (page, params, locale) = match resolve_get(app, &path, Some(&mut read_accept))? {
        // Public text
        ResolvedGet::Matched(
            GetRoute::Cached(CachedApi {
                load: CachedLoad::Text(_),
                ..
            }),
            _,
            _,
        ) => return download(app, &req, &env, &ctx, &path).await,
        // Files that are the same for everyone (cached through the Shared Renderer; the cache handles Range)
        ResolvedGet::Matched(
            GetRoute::Cached(CachedApi {
                load: CachedLoad::File(_),
                ..
            }),
            _,
            _,
        ) => return public_file(app, &req, &env, &ctx, &path).await,
        // Per user (answered by the Gate alone; the Shared Renderer is not called)
        ResolvedGet::Matched(GetRoute::LoggedIn(api), params, _) => {
            return logged_in_api(app, &req, env, &url, &path, api, params, &ctx).await
        }
        ResolvedGet::Matched(GetRoute::Page(page), params, locale) => (page, params, locale),
        #[cfg(feature = "locales")]
        ResolvedGet::Redirect(to) => return language_redirect(&url, &to),
        // Locale routing rejected this path (e.g. wrong language prefix or unavailable translation): 404 before 405 check
        #[cfg(feature = "locales")]
        ResolvedGet::LocaleNotFound => return plain(404, "Not Found"),
        #[cfg(feature = "locales")]
        ResolvedGet::Broken(why) => return Err(Error::RustError(why)),
        ResolvedGet::Unmatched => {
            // A GET to a path that has only forms or APIs is 405 (there is no page). If there is nothing, 404. Both get the Gate's standard headers
            if let Some((index, _)) = app.core.post_trie.lookup(&path) {
                let res = match PostIndex::decode(index) {
                    PostIndex::Service(i) if app.core.services[i].bare => Response::empty()?
                        .with_status(405)
                        .with_headers(write_headers()?),
                    _ => plain(405, "Method Not Allowed")?,
                };
                res.headers().set("allow", "POST")?;
                return Ok(res);
            }
            return plain(404, "Not Found");
        }
    };
    // Static generation pages (Page::prerender, Page::prerender_each): Static Assets returns the finished HTML, so what reaches the Gate is a URL that was not generated.
    // 404 without calling Load (no path back to dynamic rendering; the pages are rendered at build time by the site's own program)
    if page.prerender.is_some() {
        return plain(404, "Not Found");
    }
    // HEAD sends no body, so Islands are not started. The only_for, redirect_with, and Shared Renderer status checks still run the same as for GET
    let is_head = req.method() == Method::Head;
    // Who Cloudflare Access let in: before the session, the Shared Renderer and any Island. The Islands are told who it is.
    // The Shared Renderer is not: what it renders is cached for everyone let in
    let mut access = None;
    if let Some(guard) = &page.access {
        match guard.admit(req.headers(), &path, &ctx).await {
            Ok(identity) => access = Some(identity),
            Err(refused) => return refused,
        }
    }
    let session_need = page_session_need(page, is_head);
    // Keep session-free pages and parallel island loads on their normal path.
    // Access supplies the client identity even when there is also a site session.
    if !page.limits.is_empty() && !matches!(session_need, PageSessionNeed::BeforeSharedRenderer) {
        let user = access.as_ref().map(|person| person.subject());
        let ip = req.headers().get("cf-connecting-ip")?;
        if let Some(refused) = refuse_by_limit(
            &env,
            "GET",
            &page.pattern.source(),
            &page.limits,
            user,
            ip.as_deref(),
        )
        .await?
        {
            return Ok(refused);
        }
    }

    let (session_timing, shared_renderer_dur, mut shared_renderer_res, mut ready, mut fragments) =
        match session_need {
            PageSessionNeed::BeforeSharedRenderer => {
                let cookie_header = req.headers().get("cookie")?;
                let (_, session) =
                    load_session(app.core.sessions.as_deref(), &env, cookie_header.as_deref())
                        .await?;
                let t_session = now_ms();

                // Whether to serve the page is decided before calling the Shared Renderer (plan 7.3). Those not allowed get the same answer whether or not the page exists.
                // The current page (path and query). Used to send a guest to the login page and for an Island's deps.login_url()
                let next = match url.query() {
                    Some(q) => format!("{path}?{q}"),
                    None => path.clone(),
                };
                let login_url = app.login_link_in(&path, &next, locale);
                if let Some(mistake) =
                    only_for_mistake_response(app, &path, page.only_for.as_deref())?
                {
                    return Ok(mistake);
                }
                match decide(page.only_for.as_deref(), session.as_ref().map(|s| s.member)) {
                    Access::Allow => {}
                    Access::Login => {
                        let location = match app.guest_location_in(&path, &next, locale) {
                            None => return plain(401, "Unauthorized"),
                            Some(Ok(location)) => location,
                            Some(Err(LoginPageAsksForLogin)) => {
                                console_error!("{path}: this is the login page (App::guest_redirect) and it has only_for, so a guest can never reach it; 500. Take only_for off the login page");
                                return plain(500, "Internal Server Error");
                            }
                        };
                        let headers = write_headers()?;
                        set_location(&headers, &location)?;
                        return Ok(Response::empty()?.with_status(302).with_headers(headers));
                    }
                    Access::Forbidden => {
                        if let Some(s) = &session {
                            console_warn!("{path}: {} is not allowed", s.member.name());
                        }
                        return plain(403, "Forbidden");
                    }
                }

                if !page.limits.is_empty() {
                    let user = access
                        .as_ref()
                        .map(|person| person.subject())
                        .or_else(|| session.as_ref().map(|s| s.user.id.as_str()));
                    let ip = req.headers().get("cf-connecting-ip")?;
                    if let Some(refused) = refuse_by_limit(
                        &env,
                        "GET",
                        &page.pattern.source(),
                        &page.limits,
                        user,
                        ip.as_deref(),
                    )
                    .await?
                    {
                        return Ok(refused);
                    }
                }

                // Redirect based on user settings (plan 5.7, D30). The 302 gets no caching (a settings change takes effect on the next request)
                if let Some(f) = page.redirect {
                    let member = session.as_ref().map(|s| s.member);
                    let first = f(session.as_ref(), &params);
                    let resolved = crate::resolve_redirect(&path, first, |to| match app.find(to) {
                        // Where another application of Access decides, the visitor is sent to that page, which asks
                        Some((next, p))
                            if next.access.is_none()
                                && decide(next.only_for.as_deref(), member) == Access::Allow =>
                        {
                            next.redirect.map_or(Go::Stay, |g| g(session.as_ref(), &p))
                        }
                        _ => Go::Stay,
                    });
                    match resolved {
                        Resolved::Stay => {}
                        Resolved::To(to) => {
                            let headers = write_headers()?;
                            set_location(&headers, &to)?;
                            return Ok(Response::empty()?.with_status(302).with_headers(headers));
                        }
                        Resolved::Loop(hops) => {
                            console_warn!("{path}: redirect_with loops: {}", hops.join(" -> "))
                        }
                        Resolved::Invalid(to) => console_warn!(
                            "{path}: redirect_with returned an invalid target: {to:?}"
                        ),
                    }
                }

                // One name, one Island (2026-11-26): a name registered twice on this page would run its render function twice. Templates
                // wire their own Islands, and .layout stops a page and its layout with the same name at build time, but two documents
                // composed one after the other (.map(first).map(second)) each add theirs, so the same name can still come twice. Checked after the access decision and redirect_with (a guest still
                // gets the login page, a member not allowed 403), and before the Shared Renderer is called and any Island starts: only someone who
                // may open this page gets 500, an Island that writes (such as one that records a view) writes nothing, and the other pages
                // are served
                if let Some(twice) = registered_twice(&page.body.islands) {
                    console_error!("{path}: the Server Island \"{twice}\" is registered twice on this page (two of the templates put together for it wire the same name, such as .map(first).map(second)). Rename one placeholder");
                    return plain(500, "Internal Server Error");
                }
                // The Request passed to the Shared Renderer is rebuilt (ask_shared_renderer). It holds only the method and path: no query, no cookies, no headers.
                // Site code cannot touch it (plan 5.2).
                // What the page is cached under goes in ctx.props, which is part of the cache key (crate::cache::shared_renderer_props):
                // - the Worker's version, so that a deploy starts from an empty cache;
                // - for a page with a Shared Renderer per member type, the member type name too, so the cache splits per member type.
                //   User is not passed (plan 7.3);
                // - for a page kept across deploys, what its HTML was made of in place of the version, so a later deploy finds it
                let Some(version) = worker_version(&env) else {
                    return version_missing(&path);
                };
                let member_name = match (&session, page.body.per_member) {
                    (Some(s), true) => Some(s.member.name()),
                    _ => None,
                };
                let kept = page.kept_key(html_key(app));
                let props =
                    crate::cache::shared_renderer_props(&version, member_name, kept.as_deref());
                // Fragments are streamed in the order they complete. A failed Island shows a failure message in its own region only (plan 8.1).
                // Islands start at the same time the Shared Renderer is called (V12. Starting them after waiting for the Shared Renderer delayed everything by the Shared Renderer's time on a cache miss).
                // The order sent does not change (after the Shared Renderer). If the Shared Renderer is not 200, the results are discarded.
                // So an Island may start running even when the page is a 404. An Island that writes must check for itself that its target exists
                let mut fragments = if is_head {
                    FuturesUnordered::new()
                } else {
                    spawn_islands(
                        &page.body.islands,
                        GetDeps {
                            bindings: app.bindings(&env),
                            cookie_header,
                            login_url,
                            access,
                        },
                        session,
                        params,
                        url.query(),
                        locale,
                        app.core.island_timeout,
                        app.core.generated.page_scripts,
                        app.core.generated.page_styles,
                        t0,
                    )
                };
                // Keep advancing Islands while waiting for the Shared Renderer response. Fragments that finish first are buffered
                let mut ready: Vec<Result<Vec<u8>>> = Vec::new();
                let t_shared_renderer_start = now_ms();
                let mut shared_renderer_fut =
                    Box::pin(ask_shared_renderer(app, &env, &ctx, &path, props, None));
                let shared_renderer_res = loop {
                    if fragments.is_empty() {
                        break shared_renderer_fut.await?;
                    }
                    match futures_util::future::select(shared_renderer_fut, fragments.next()).await
                    {
                        futures_util::future::Either::Left((res, _)) => break res?,
                        futures_util::future::Either::Right((fragment, rest)) => {
                            ready.extend(fragment.filter(sends_something));
                            shared_renderer_fut = rest;
                        }
                    }
                };
                let t_shared_renderer = now_ms();
                (
                    SessionTiming::Measured(t_session.saturating_sub(t0)),
                    t_shared_renderer.saturating_sub(t_shared_renderer_start),
                    shared_renderer_res,
                    ready,
                    fragments,
                )
            }
            PageSessionNeed::None => {
                if let Some(twice) = registered_twice(&page.body.islands) {
                    console_error!("{path}: the Server Island \"{twice}\" is registered twice on this page (two of the templates put together for it wire the same name, such as .map(first).map(second)). Rename one placeholder");
                    return plain(500, "Internal Server Error");
                }
                let Some(version) = worker_version(&env) else {
                    return version_missing(&path);
                };
                let kept = page.kept_key(html_key(app));
                let props = crate::cache::shared_renderer_props(&version, None, kept.as_deref());
                let t_shared_renderer_start = now_ms();
                let shared_renderer_res =
                    ask_shared_renderer(app, &env, &ctx, &path, props, None).await?;
                let t_shared_renderer = now_ms();
                (
                    SessionTiming::Measured(0),
                    t_shared_renderer.saturating_sub(t_shared_renderer_start),
                    shared_renderer_res,
                    Vec::new(),
                    FuturesUnordered::new(),
                )
            }
            PageSessionNeed::ForIslands => {
                if let Some(twice) = registered_twice(&page.body.islands) {
                    console_error!("{path}: the Server Island \"{twice}\" is registered twice on this page (two of the templates put together for it wire the same name, such as .map(first).map(second)). Rename one placeholder");
                    return plain(500, "Internal Server Error");
                }
                let Some(version) = worker_version(&env) else {
                    return version_missing(&path);
                };
                let kept = page.kept_key(html_key(app));
                let props = crate::cache::shared_renderer_props(&version, None, kept.as_deref());

                let cookie_header = req.headers().get("cookie")?;
                let query_str = url.query().map(str::to_string);
                let next = match query_str.as_deref() {
                    Some(q) => format!("{path}?{q}"),
                    None => path.clone(),
                };
                let login_url = app.login_link_in(&path, &next, locale);
                let islands = page.body.islands.clone();
                let islands_for_err = islands.clone();
                let timeout = app.core.island_timeout;
                let page_scripts = app.core.generated.page_scripts;
                let page_styles = app.core.generated.page_styles;
                let lang = locale;

                let sessions_cfg = app.core.sessions.clone();
                let session_env = env.clone();
                let session_cookie = cookie_header.clone();
                let deps = GetDeps {
                    bindings: app.bindings(&env),
                    cookie_header,
                    login_url,
                    access,
                };
                let t_session_start = now_ms();
                let session_fut: Boxed<Result<Option<Session>>> = Box::pin(async move {
                    let (_, session) = load_session(
                        sessions_cfg.as_deref(),
                        &session_env,
                        session_cookie.as_deref(),
                    )
                    .await?;
                    Ok(session)
                });

                let t_shared_renderer_start = now_ms();
                let overlapped = overlap_shared_renderer_and_session(
                    ask_shared_renderer(app, &env, &ctx, &path, props, None),
                    session_fut,
                    Response::status_code,
                    move |session| {
                        spawn_islands(
                            &islands,
                            deps,
                            session,
                            params,
                            query_str.as_deref(),
                            lang,
                            timeout,
                            page_scripts,
                            page_styles,
                            t0,
                        )
                    },
                    move |e, elapsed| {
                        console_error!("session: {e}");
                        failed_island_patches(&islands_for_err, page_scripts, page_styles, elapsed)
                    },
                    now_ms,
                    t0,
                    t_session_start,
                    t_shared_renderer_start,
                )
                .await?;
                let mut shared_renderer_res = overlapped.shared_renderer_res;
                let status = shared_renderer_res.status_code();
                let headers = page_response_headers(
                    app,
                    &shared_renderer_res,
                    overlapped.session_timing,
                    overlapped.shared_renderer_dur,
                )?;
                let tail = stream::once(async { Ok::<Vec<u8>, Error>(TAIL.as_bytes().to_vec()) });
                let seen = if page_styles.is_empty() {
                    Vec::new()
                } else {
                    let mask = shared_renderer_res
                        .headers()
                        .get(SHARED_RENDERER_STYLES_HEADER)?
                        .unwrap_or_default();
                    hermet_syntax::decode_styles_mask(&mask, page_styles.len())
                };
                let patches = dedup_patch_styles(overlapped.patches, page_styles, seen);
                let body = OverlapStream::new(shared_renderer_res.stream()?, patches).chain(tail);
                return Ok(Response::from_stream(body)?
                    .with_status(status)
                    .with_headers(headers));
            }
        };

    let status = shared_renderer_res.status_code();
    let headers = page_response_headers(
        app,
        &shared_renderer_res,
        session_timing,
        shared_renderer_dur,
    )?;
    let tail = stream::once(async { Ok::<Vec<u8>, Error>(TAIL.as_bytes().to_vec()) });
    if status != 200 {
        ready.clear();
        fragments.clear();
    }
    // HEAD sends no body, so the Shared Renderer's body is not streamed either (headers and status are the same as GET)
    if is_head {
        return Ok(Response::empty()?.with_status(status).with_headers(headers));
    }
    let page_styles = app.core.generated.page_styles;
    let seen = if page_styles.is_empty() {
        Vec::new()
    } else {
        let mask = shared_renderer_res
            .headers()
            .get(SHARED_RENDERER_STYLES_HEADER)?
            .unwrap_or_default();
        hermet_syntax::decode_styles_mask(&mask, page_styles.len())
    };
    let patches: PatchStream = Box::pin(
        stream::iter(ready).chain(fragments.filter(|f| std::future::ready(sends_something(f)))),
    );
    let patches = dedup_patch_styles(patches, page_styles, seen);
    let body = OverlapStream::new(shared_renderer_res.stream()?, patches).chain(tail);
    Ok(Response::from_stream(body)?
        .with_status(status)
        .with_headers(headers))
}

/// Forms and APIs (plan chapter 12). State-changing requests go only through here.
/// The Origin is always checked before the handler is called. Site code cannot turn this off.
async fn write(
    app: &App,
    mut req: Request,
    env: Env,
    shared_renderer: Fetcher,
    url: &worker::Url,
    path: &str,
    ctx: &Context,
) -> Result<Response> {
    enum Kind<'a> {
        Form(&'a FormRoute),
        Api(&'a WriteFn, &'a Caller, &'a [crate::Limit]),
    }
    let route = match app
        .core
        .post_trie
        .lookup(path)
        .map(|(index, _)| PostIndex::decode(index))
    {
        // Webhooks and program APIs are accepted under a protection of their own (a signature, a token), not the Origin check
        Some(PostIndex::Service(i)) => {
            let route = &app.core.services[i];
            // What the handler works with: nobody is logged in, and no cookie is read
            let deps = Deps {
                bindings: app.bindings(&env),
                cookie_header: None,
                shared_renderer,
                sessions: app.session_ctl(&env, None, None),
                queue: app.core.purge_queue,
                ip: None,
                access: None,
            };
            return (route.run)(ServiceCall {
                req,
                env,
                deps,
                self_origin: url.origin().ascii_serialization(),
                allow: app.allow_for(path),
            })
            .await;
        }
        Some(PostIndex::Form(i)) => Kind::Form(&app.core.forms[i]),
        Some(PostIndex::Api(i)) => match &app.core.apis[i] {
            Api {
                handle: ApiHandle::Post(h, caller),
                limits,
                ..
            } => Kind::Api(h, caller, limits),
            _ => unreachable!("post_trie only indexes POST APIs"),
        },
        None => {
            // A POST etc. to a path that has only a page or GET API is 405
            if app.find_get(path).is_some() || app.core.get_api_trie.lookup(path).is_some() {
                let res = plain(405, "Method Not Allowed")?;
                res.headers().set("allow", "GET, HEAD")?;
                return Ok(res);
            }
            return plain(404, "Not Found");
        }
    };
    if req.method() != Method::Post {
        let res = plain(405, "Method Not Allowed")?;
        res.headers().set("allow", app.allow_for(path))?;
        return Ok(res);
    }

    let headers = req.headers();
    let site = headers.get("sec-fetch-site")?;
    let origin = headers.get("origin")?;
    let self_origin = url.origin().ascii_serialization();
    if !origin_allowed("POST", site.as_deref(), origin.as_deref(), &self_origin) {
        console_warn!(
            "cross-origin POST {path} refused: sec-fetch-site={site:?} origin={origin:?}"
        );
        return plain(403, "Forbidden");
    }
    // only_for: who may send it is decided right after the Origin check, before anything about the body (its size, its
    // type) is looked at. Whatever they sent, another member type gets 403, and a guest is sent to the login page by a
    // form on a site with App::guest_redirect (303), or gets 401 (an API, or no login page) (2026-11-28, review)
    // Without only_for the session is read later, after the body's size and type are checked: a request refused for
    // those costs no KV reads, as before
    let cookie_header = headers.get("cookie")?;
    // Where the form was sent from: for the guest sent to log in, and for the login link of the page shown again for
    // input that is not accepted. Read here, before the body is (the headers borrow the request)
    let referer = headers.get("referer")?;
    // Who may send it: what is declared on the form, and what the path of the API says
    let (logged_in, only_for) = match &route {
        Kind::Form(f) => (false, f.only_for.as_deref()),
        Kind::Api(_, Caller::Anyone | Caller::Access(_), _) => (false, None),
        Kind::Api(_, Caller::LoggedIn(only_for), _) => (true, only_for.as_deref()),
    };
    let limits: &[crate::Limit] = match &route {
        Kind::Form(f) => &f.limits,
        Kind::Api(_, _, limits) => limits,
    };
    // For a limit counted per client (a guest is counted by the connecting IP). Only this header is read for it
    let ip = if limits_by_client(limits) {
        headers.get("cf-connecting-ip")?
    } else {
        None
    };
    let guard = match &route {
        Kind::Form(f) => f.access.as_ref(),
        Kind::Api(_, Caller::Access(guard), _) => Some(guard),
        Kind::Api(..) => None,
    };
    let mut access = None;
    if let Some(guard) = guard {
        match guard.admit(headers, path, ctx).await {
            Ok(identity) => access = Some(identity),
            Err(refused) => return refused,
        }
    }
    let mut loaded = None;
    if logged_in || only_for.is_some() {
        let (id, session) =
            load_session(app.core.sessions.as_deref(), &env, cookie_header.as_deref()).await?;
        // A form (not an API) on a site with a login page sends a guest there, to come back to the page the form was on
        let guest_to = match &route {
            // A Referer that is the form's own address, where no page answers (a second submission from the page shown
            // for refused input), is not a page to come back to: the guest goes back to the top page. The login page is in
            // the language of the page the form was sent from, as its path says: the body, where the form's language is,
            // is not read before only_for. A page that cannot be known is the top page, in the default language
            Kind::Form(_) => {
                let sent_from = crate::form_sent_from(
                    referer.as_deref(),
                    &self_origin,
                    path,
                    app.find(path).is_some(),
                )
                .unwrap_or("/");
                app.login_page_for(sent_from.split('?').next().unwrap_or(sent_from))
                    .map(|login| login_location(&login, sent_from))
            }
            _ => None,
        };
        if let Some(refused) = refuse_by_member(app, path, only_for, session.as_ref(), guest_to)? {
            return Ok(refused);
        }
        if logged_in && session.is_none() {
            return plain(401, "Unauthorized");
        }
        loaded = Some((id, session));
    }

    // What reads the body: this function, or the form itself for one with a file
    enum Reads<'a> {
        Text(&'a WriteFn),
        Upload(&'a UploadFn),
    }
    let is_form = matches!(route, Kind::Form(_));
    let (want, reads) = match route {
        Kind::Form(FormRoute {
            handle: FormHandle::Fields(h),
            ..
        }) => ("application/x-www-form-urlencoded", Reads::Text(h)),
        Kind::Form(FormRoute {
            handle: FormHandle::Upload(h),
            ..
        }) => ("multipart/form-data", Reads::Upload(h)),
        Kind::Api(h, _, _) => ("application/json", Reads::Text(h)),
    };
    let length = headers
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok());
    if matches!(reads, Reads::Text(_)) && length.is_some_and(|n| n > BODY_LIMIT) {
        return plain(413, "Payload Too Large");
    }
    let content_type = headers
        .get("content-type")?
        .unwrap_or_default()
        .to_ascii_lowercase();
    if content_type.split(';').next().map(str::trim) != Some(want) {
        if is_form {
            console_warn!("POST {path}: the form was sent as {content_type:?}, and the route takes {want} (the enctype of the form in the page)");
        }
        return plain(415, "Unsupported Media Type");
    }
    // The declared limits: after who may send it and what the headers say of the body, before the body is read.
    // Limits that are all per route need no session, so they are applied before the session is read: past such a brake
    // a flood costs no KV reads, whatever session cookies it carries
    let by_client = limits_by_client(limits);
    if !by_client {
        if let Some(refused) = refuse_by_limit(&env, "POST", path, limits, None, None).await? {
            return Ok(refused);
        }
    }
    let (session_id, session) = match loaded {
        Some(pair) => pair,
        None => load_session(app.core.sessions.as_deref(), &env, cookie_header.as_deref()).await?,
    };
    if by_client {
        // At cloudflare_access(…) a client is the person Access let in, whatever session the browser has beside it
        let user = access
            .as_deref()
            .map(crate::AccessIdentity::subject)
            .or(session.as_ref().map(|s| s.user.id.as_str()));
        if let Some(refused) =
            refuse_by_limit(&env, "POST", path, limits, user, ip.as_deref()).await?
        {
            return Ok(refused);
        }
    }
    // For the counts Hermet keeps per client in a handler (wrong login codes). Only this header is read for it
    let client_ip = headers.get("cf-connecting-ip")?;
    // Count while reading and cut off beyond the limit, so the limit also applies to transfers without Content-Length (chunked)
    let body = match reads {
        Reads::Text(_) => match read_limited(&mut req, BODY_LIMIT).await? {
            Some(body) => body,
            None => return plain(413, "Payload Too Large"),
        },
        Reads::Upload(_) => String::new(),
    };

    let mut sessions = app.session_ctl(&env, session_id, session.clone());
    if sessions.cfg.is_some() && sessions.cookie.is_none() {
        sessions.unchecked_key = cookie_header
            .as_deref()
            .and_then(|h| cookie_value(h, &crate::session::session_cookie()))
            .and_then(crate::parse_session_cookie)
            .map(|cookie| cookie.key);
    }
    let for_islands = (session.clone(), cookie_header.clone(), access.clone());
    let make = || {
        let deps = Deps {
            bindings: app.bindings(&env),
            cookie_header,
            shared_renderer,
            sessions,
            queue: app.core.purge_queue,
            ip: client_ip,
            access,
        };
        match reads {
            Reads::Text(handle) => handle(deps, session, body),
            Reads::Upload(handle) => handle(deps, session, req),
        }
    };
    // On a site built with languages, the handler's work keeps a record of {hermet:lang-field} written where no language
    // is known, from the call that makes it to its end (crate::locale::Watched)
    #[cfg(feature = "locales")]
    let (answer, field_refused) = crate::locale::watch(|| in_site(app, make)).await;
    #[cfg(not(feature = "locales"))]
    let answer = in_site(app, make).await;
    match answer {
        Ok(response) if is_form => form_redirect_guard(app, path, response),
        Ok(response) => Ok(response),
        Err(Reject::Invalid(page)) if is_form => {
            // The page shown again has a form that sends no language, or a part of it does: a 500 rather than a page
            // whose form is refused. A redirect or an API's answer is left as it is (the handler may have written
            // something already), with the reason in the log as it was written
            #[cfg(feature = "locales")]
            if field_refused {
                console_error!(
                    "POST {path}: the page shown for input that was not accepted: {}",
                    crate::locale::FIELD_WITHOUT_LANGUAGE
                );
                return plain(500, "Internal Server Error");
            }
            invalid_response(
                app,
                &env,
                url,
                path,
                page,
                for_islands.0,
                for_islands.1,
                for_islands.2,
                referer.as_deref(),
                &self_origin,
            )
            .await
        }
        Err(reject) => reject_response(path, reject),
    }
}

/// The answer to a form whose input was not accepted (`Reject::Invalid`): the page the handler rendered, with status 422.
/// Nothing was saved, so there is nothing a reload could send twice, and the response is `private, no-store`: it is this
/// visitor's alone. The same checks as a page from the Shared Renderer run on the HTML (placeholders against the wired Islands,
/// the place of `{hermet:head}`); the document's Server Islands run and are sent after the page, as on a page.
/// Everything is put together before the response starts: this is not a page to be fast on.
///
/// The Islands get the session as it was when the form arrived, not as the handler may have left it: a handler that
/// changes the session (`sessions().set`, `start`, `end`) and then answers `Reject::Invalid` shows Islands of the
/// session before. They run once more for this response, like on any page view: an Island that writes (one that records
/// a view) writes for a refused input too.
#[allow(clippy::too_many_arguments)]
async fn invalid_response(
    app: &App,
    env: &Env,
    url: &worker::Url,
    path: &str,
    page: InvalidPage,
    session: Option<Session>,
    cookie_header: Option<String>,
    access: Option<std::rc::Rc<crate::AccessIdentity>>,
    referer: Option<&str>,
    self_origin: &str,
) -> Result<Response> {
    if let Some(twice) = registered_twice(&page.islands) {
        console_error!("POST {path}: the Server Island \"{twice}\" is registered twice on the page shown for input that was not accepted");
        return plain(500, "Internal Server Error");
    }
    #[cfg(feature = "locales")]
    if let Some(why) = &page.other_language {
        console_error!("POST {path}: the page shown for input that was not accepted: {why}");
        return plain(500, "Internal Server Error");
    }
    let registered: Vec<&str> = page.islands.iter().map(|i| i.name).collect();
    let (mut body, styles_mask) = match postprocess_owned_html(
        page.html,
        &registered,
        crate::head(),
        app.core.generated.page_scripts,
        app.core.generated.page_styles,
        app.core.generated.lazy_head,
        None,
    ) {
        // As on a page from the Shared Renderer: validate, cut at </body>, and keep only the JS of the elements this page has (<script for="x-…">)
        Ok(out) => out,
        Err(problem) => {
            console_error!(
                "POST {path}: the page shown for input that was not accepted: {problem}"
            );
            return plain(500, "Internal Server Error");
        }
    };
    // The login link an Island may show comes back to the page the form was sent from (App::form_login_link)
    let form_next = match url.query() {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    };
    let login_url = app.form_login_link(
        path,
        &form_next,
        app.find(path).is_some(),
        referer,
        self_origin,
    );
    let deps = GetDeps {
        bindings: app.bindings(env),
        cookie_header,
        login_url,
        access,
    };
    let t0 = now_ms();
    let timeout = app.core.island_timeout;
    let page_scripts = app.core.generated.page_scripts;
    let page_styles = app.core.generated.page_styles;
    let fragments = futures_util::future::join_all(page.islands.iter().map(|island| {
        let name = island.name;
        // The language the page was written in: the form's, for a handler that takes it (context::Form<Lang>). Its
        // Islands get it, and are made and polled in it: their views write it too. Nothing on a site without the feature, whose
        // closure takes nothing more
        #[cfg(feature = "locales")]
        let language = page.language;
        #[cfg(not(feature = "locales"))]
        let language = ();
        let fut = crate::locale::island_in(language, || (island.render)(
            deps.clone(),
            session.clone(),
            // No path values: a form's path is fixed (no {param}: fixed_write_path). So the page shown here is meant to
            // be the form's own page. A page of another path whose Islands read its {param} (a product page shown by a
            // form at /cart/add) would have Islands that find no value: this answer is not for that
            RouteParams::default(),
            Query(crate::island_query(if island.query_keys.is_empty() { "" } else { url.query().unwrap_or("") }, island.query_keys)),
            language,
        ));
        async move {
            let outcome = match futures_util::future::select(fut, Box::pin(worker::Delay::from(timeout))).await {
                futures_util::future::Either::Left((res, _)) => {
                    if let Err(ref e) = res {
                        console_error!("island {name}: {e}");
                    }
                    Some(res)
                }
                futures_util::future::Either::Right(_) => {
                    console_warn!("island {name}: timed out after {} ms (App::island_timeout)", timeout.as_millis());
                    None
                }
            };
            let Some(html) = island_outcome_html(outcome) else {
                return String::new();
            };
            let styles = hermet_syntax::fragment_styles(&html, page_styles);
            let scripts = hermet_syntax::fragment_scripts(&html, page_scripts);
            format!("{styles}{scripts}<hermet-patch for=\"{name}\" data-ms=\"0-{}\" hidden>{html}<hermet-end></hermet-end></hermet-patch>\n", now_ms() - t0)
        }
    }))
    .await;
    let extra = fragments.iter().map(String::len).sum::<usize>() + TAIL.len();
    body.reserve(extra);
    let mut seen = if page_styles.is_empty() {
        Vec::new()
    } else {
        hermet_syntax::decode_styles_mask(&styles_mask, page_styles.len())
    };
    for fragment in &fragments {
        if let Some(deduped) =
            hermet_syntax::dedup_fragment_styles(fragment, page_styles, &mut seen)
        {
            body.push_str(&deduped);
        } else {
            body.push_str(fragment);
        }
    }
    body.push_str(TAIL);
    let headers = Headers::new();
    headers.set("content-type", "text/html; charset=utf-8")?;
    headers.set("cache-control", "private, no-store")?;
    headers.set("content-security-policy", app.core.generated.csp)?;
    headers.set("x-content-type-options", "nosniff")?;
    headers.set("referrer-policy", "strict-origin-when-cross-origin")?;
    Ok(Response::ok(body)?.with_status(422).with_headers(headers))
}

/// Checks the destination of a form's 303 against the declared external origins (`form_redirects`). For an undeclared external destination, 500 without redirecting
/// (the browser would stop it with the CSP form-action, leaving the user on a page with no explanation, so it is stopped here as a site configuration error).
/// Only the destination origin is logged.
fn form_redirect_guard(app: &App, path: &str, response: Response) -> Result<Response> {
    let Some(location) = response.headers().get("location")? else {
        return Ok(response);
    };
    match crate::http::form_redirect_check(&location, app.core.generated.form_redirects) {
        Ok(()) => Ok(response),
        Err(origin) => {
            console_error!(
                "POST {path}: form redirect to {origin} is not declared in form_redirects; 500"
            );
            plain(500, "Internal Server Error")
        }
    }
}

/// Public text (plan 12.1, stage 2 of D32). As with pages, the Shared Renderer is called with a GET that holds only the path (no query, cookies,
/// or headers). Headers are reset here. If the Shared Renderer's Content-Type is not identical to one on the allow list, it is not returned.
async fn download(
    app: &App,
    req: &Request,
    env: &Env,
    ctx: &Context,
    path: &str,
) -> Result<Response> {
    // Cached under the Worker's version: a deploy starts empty
    let Some(version) = worker_version(env) else {
        return version_missing(path);
    };
    let props = crate::cache::shared_renderer_props(&version, None, None);
    let mut shared_renderer_res = ask_shared_renderer(app, env, ctx, path, props, None).await?;
    let status = shared_renderer_res.status_code();
    let content_type = shared_renderer_res
        .headers()
        .get("content-type")?
        .unwrap_or_default();
    let headers = Headers::new();
    match (status, TextKind::from_content_type(&content_type)) {
        (200, Some(kind)) => headers.set("content-type", kind.content_type())?,
        (200, None) => {
            console_error!("{path}: the Shared Renderer Content-Type is not on the public text allowlist ({content_type:?})");
            return plain(500, "Internal Server Error");
        }
        _ => headers.set("content-type", "text/plain; charset=utf-8")?,
    }
    headers.set("cache-control", "no-cache")?;
    headers.set("content-security-policy", TEXT_CSP)?;
    headers.set("x-content-type-options", "nosniff")?;
    if let Some(cache) = shared_renderer_res.headers().get("cf-cache-status")? {
        headers.set("x-hermet-shared-renderer-cache", &cache)?;
    }
    if let Some(cc) = shared_renderer_res.headers().get("cache-control")? {
        headers.set("x-hermet-shared-renderer-cache-control", &cc)?;
    }
    if req.method() == Method::Head {
        return Ok(Response::empty()?.with_status(status).with_headers(headers));
    }
    // The body is streamed through, as with pages (not buffered; even a large sitemap does not delay the first byte or use Gate memory)
    Ok(Response::from_stream(shared_renderer_res.stream()?)?
        .with_status(status)
        .with_headers(headers))
}

/// A GET API per user (`Api::get(logged_in(…), …)`, `only_for(…)`). On every request, a Range request included, the checks
/// of [`admit_get`] come before the handler. At `cloudflare_access(…)` the token is verified before them: a refusal is a 403
/// in either order. Responses, refusals included, are `private, no-store`.
#[allow(clippy::too_many_arguments)]
async fn logged_in_api(
    app: &App,
    req: &Request,
    env: Env,
    url: &worker::Url,
    path: &str,
    api: &LoggedInApi,
    params: RouteParams,
    ctx: &Context,
) -> Result<Response> {
    let head = req.method() == Method::Head;
    let mut res = logged_in_api_inner(app, req, env, url, path, api, params, head, ctx).await?;
    let h = res.headers_mut();
    h.set("cache-control", "private, no-store")?;
    h.set("x-content-type-options", "nosniff")?;
    h.set("content-security-policy", TEXT_CSP)?;
    Ok(res)
}

#[allow(clippy::too_many_arguments)]
async fn logged_in_api_inner(
    app: &App,
    req: &Request,
    env: Env,
    url: &worker::Url,
    path: &str,
    api: &LoggedInApi,
    params: RouteParams,
    head: bool,
    ctx: &Context,
) -> Result<Response> {
    let mut access = None;
    if let Some(guard) = &api.access {
        match guard.admit(req.headers(), path, ctx).await {
            Ok(identity) => access = Some(identity),
            Err(refused) => return refused,
        }
    }
    let need = match access.as_deref() {
        Some(identity) => GetNeed::Person(identity),
        None => GetNeed::User(api.only_for.as_deref()),
    };
    let Admitted {
        cookie_header,
        session,
        query,
    } = match admit_get(
        app,
        req,
        &env,
        url,
        path,
        &api.pattern.source(),
        need,
        &api.limits,
    )
    .await?
    {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(refused),
    };
    // admit_get has answered everyone else already
    let who = match (access, session) {
        (Some(identity), _) => Who::Access(identity),
        (None, Some(session)) => Who::User(session),
        (None, None) => return plain(401, "Unauthorized"),
    };
    let deps = GetDeps {
        bindings: app.bindings(&env),
        cookie_header,
        login_url: None,
        access: None,
    };
    let ctx = PrivateCall {
        deps,
        who,
        params,
        query,
    };
    let load = match &api.load {
        PrivateLoad::File(load) => load,
        PrivateLoad::Text(load) => {
            return match in_site(app, || load(ctx)).await {
                Ok(Some(text)) => {
                    let out = Headers::new();
                    out.set("content-type", text.kind().content_type())?;
                    Ok(if head {
                        Response::empty()?
                    } else {
                        Response::ok(text.body)?
                    }
                    .with_headers(out))
                }
                Ok(None) => plain(404, "Not Found"),
                Err(reject) => reject_response(path, reject),
            };
        }
    };
    let found = match in_site(app, || load(ctx)).await {
        Ok(Some(found)) => found,
        Ok(None) => return plain(404, "Not Found"),
        Err(reject) => return reject_response(path, reject),
    };
    let headers = req.headers();
    // With If-Range, Range is not used (crate::usable_range). Range on HEAD is not used either (crate::range_for_method)
    let range_header = crate::range_for_method(
        !head,
        crate::usable_range(headers.get("range")?, headers.get("if-range")?.as_deref()),
    );
    let out = Headers::new();
    out.set("content-type", found.kind.content_type())?;
    out.set("accept-ranges", "bytes")?;
    out.set(
        "content-disposition",
        &crate::content_disposition(found.inline, found.filename.as_deref()),
    )?;
    let part = |out: &Headers, start: u64, end: u64, size: u64| -> Result<()> {
        out.set("content-range", &format!("bytes {start}-{end}/{size}"))?;
        out.set("content-length", &(end - start + 1).to_string())
    };
    let unsatisfiable = |size: u64| -> Result<Response> {
        let res = plain(416, "Range Not Satisfiable")?;
        res.headers()
            .set("content-range", &format!("bytes */{size}"))?;
        Ok(res)
    };
    match found.source {
        FileSource::Bytes(body) => {
            let size = body.len() as u64;
            match crate::parse_range(range_header.as_deref(), size) {
                ByteRange::Unsatisfiable => unsatisfiable(size),
                ByteRange::Part { start, end } => {
                    part(&out, start, end, size)?;
                    // HEAD has no body: Response::empty, as for R2 and public files, so that the Content-Length set above stands
                    let res = if head {
                        Response::empty()?
                    } else {
                        Response::from_bytes(body[start as usize..=end as usize].to_vec())?
                    };
                    Ok(res.with_status(206).with_headers(out))
                }
                ByteRange::Full => {
                    out.set("content-length", &size.to_string())?;
                    let res = if head {
                        Response::empty()?
                    } else {
                        Response::from_bytes(body)?
                    };
                    Ok(res.with_headers(out))
                }
            }
        }
        FileSource::R2 { bucket, key } => {
            let bucket = env.bucket(&bucket)?;
            // HEAD answers only the size (Range is ignored)
            if head {
                let Some(meta) = bucket.head(key).await? else {
                    return plain(404, "Not Found");
                };
                out.set("content-length", &meta.size().to_string())?;
                return Ok(Response::empty()?.with_headers(out));
            }
            // R2 is read once: the Range is passed to get in its pre-size form, and the size and the range actually read are learned from the result.
            // Before, the size was checked with head and then get was called (twice), and if the file was replaced in between, the new version was read
            // with a range decided from the old size (a guard that re-read with a matching etag had been added). Reading once avoids that mismatch (2026-11-20).
            // Only when the range is outside the file is a head added, to get the size to write in the 416
            let request = crate::range_request(range_header.as_deref());
            if request == crate::RangeRequest::Unsatisfiable {
                let Some(meta) = bucket.head(key).await? else {
                    return plain(404, "Not Found");
                };
                return unsatisfiable(meta.size());
            }
            let r2_range = || match request {
                crate::RangeRequest::From { start } => {
                    Some(worker::Range::OffsetToEnd { offset: start })
                }
                crate::RangeRequest::Span { start, end } => Some(worker::Range::OffsetWithLength {
                    offset: start,
                    length: end - start + 1,
                }),
                crate::RangeRequest::Suffix { n } => Some(worker::Range::Suffix { suffix: n }),
                crate::RangeRequest::Full | crate::RangeRequest::Unsatisfiable => None,
            };
            let ranged = r2_range().is_some();
            let mut found = None;
            for attempt in 0..2 {
                let get = bucket.get(key.clone());
                let got = match r2_range() {
                    Some(r) => get.range(r).execute().await,
                    None => get.execute().await,
                };
                match got {
                    Ok(Some(object)) => {
                        found = Some(object);
                        break;
                    }
                    Ok(None) => return plain(404, "Not Found"),
                    // When the range is outside the file, R2 refuses with "The requested range is not satisfiable (10039)". The size for the 416
                    // comes from head. If the file was replaced after the get by a larger version and the range fits the new size, the ranged get is
                    // retried once (before, a 416 was returned with the new size even though the range was inside, and seeking could fail. Fixed 2026-11-20 after review)
                    Err(e) if ranged && is_r2_range_error(&e.to_string()) => {
                        let Some(meta) = bucket.head(key.clone()).await? else {
                            return plain(404, "Not Found");
                        };
                        if matches!(request.resolve(meta.size()), ByteRange::Part { .. }) {
                            if attempt == 0 {
                                continue;
                            }
                            // Even after the retry, R2 said out of range again while head said in range (replaced again in a row). The range is valid, so instead of 416,
                            // answer to try again shortly (fixed 2026-11-20 after review)
                            console_warn!("{path}: the R2 object kept being replaced while it was read. Returning 503");
                            let res = plain(503, "Service Unavailable")?;
                            res.headers().set("retry-after", "1")?;
                            return Ok(res);
                        }
                        return unsatisfiable(meta.size());
                    }
                    Err(e) => return Err(e),
                }
            }
            let Some(object) = found else {
                return plain(500, "Internal Server Error");
            };
            let size = object.size();
            // The range actually read (R2 truncates what overflows and returns the offset and length)
            let read = if ranged {
                match object.range()? {
                    worker::Range::OffsetWithLength { offset, length } if length > 0 => {
                        Some((offset, offset + length - 1))
                    }
                    worker::Range::OffsetToEnd { offset } if offset < size => {
                        Some((offset, size - 1))
                    }
                    worker::Range::Prefix { length } if length > 0 && size > 0 => {
                        Some((0, length.min(size) - 1))
                    }
                    worker::Range::Suffix { suffix } if suffix > 0 && size > 0 => {
                        Some((size.saturating_sub(suffix), size - 1))
                    }
                    _ => return unsatisfiable(size),
                }
            } else {
                None
            };
            let Some(body) = object.body() else {
                return plain(404, "Not Found");
            };
            let stream = body.stream()?;
            match read {
                Some((start, end)) => {
                    part(&out, start, end, size)?;
                    Ok(fixed_length(stream, end - start + 1)?
                        .with_status(206)
                        .with_headers(out))
                }
                None => {
                    out.set("content-length", &size.to_string())?;
                    Ok(fixed_length(stream, size)?.with_headers(out))
                }
            }
        }
    }
}

/// Whether this is the error R2 returns when the range is outside the file (code 10039).
fn is_r2_range_error(message: &str) -> bool {
    message.contains("10039") || message.to_ascii_lowercase().contains("not satisfiable")
}

/// A fixed-length streamed response. For a normal streamed response, Workers drops Content-Length and uses chunked, so
/// it goes through FixedLengthStream to set Content-Length (used for seeking and download progress).
fn fixed_length(
    stream: impl futures_util::Stream<Item = Result<Vec<u8>>> + 'static,
    length: u64,
) -> Result<Response> {
    let fixed: worker::worker_sys::FixedLengthStream =
        worker::FixedLengthStream::wrap(stream, length).into();
    Response::from_body(ResponseBody::Stream(fixed.readable()))
}

/// Webhooks (plan 12.1, D33). Verifies the signature before calling the handler. The response is only a status code.
async fn webhook(hook: &Webhook, call: ServiceCall) -> Result<Response> {
    let ServiceCall {
        mut req,
        env,
        deps,
        allow,
        ..
    } = call;
    let path = hook.pattern.source();
    let path = path.as_str();
    if req.method() != Method::Post {
        let res = plain(405, "Method Not Allowed")?;
        res.headers().set("allow", allow)?;
        return Ok(res);
    }
    let headers = req.headers().clone();
    // Refuse requests from a browser (closes, separately from signatures, the path of having another site's page send them).
    // Page JS cannot add or remove Sec-Fetch-Site, and current browsers always send it. Origin alone is not a reason to refuse
    // (so that relays of valid signatures and verification clients are not refused. Decided 2026-11-20 after a review comment)
    if let Some(site) = headers.get("sec-fetch-site")? {
        console_warn!("webhook {path}: browser request refused (sec-fetch-site={site:?})");
        return plain(403, "Forbidden");
    }
    if headers
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > crate::WEBHOOK_BODY_LIMIT)
    {
        return plain(413, "Payload Too Large");
    }
    let Some(body) = read_limited_bytes(&mut req, crate::WEBHOOK_BODY_LIMIT).await? else {
        return plain(413, "Payload Too Large");
    };
    // Secrets are read from secrets. The first secret is required; if it cannot be read, it is a configuration error, so 500 (fail closed).
    // Secrets added with .or() are only for the rotation period, so they are optional
    // (fixed 2026-11-20 after a review comment. Before, unreadable names were silently skipped, so even if the new secret was forgotten,
    //  it kept working while the old secret remained, and once the sender started signing only with the new secret, every valid notification got 400)
    let read = |name: &str| {
        env.secret(name)
            .ok()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
    };
    let Some(first) = read(hook.verify.secrets[0]) else {
        console_error!(
            "webhook {path}: the signing secret ({}) is not configured",
            hook.verify.secrets[0]
        );
        return plain(500, "Internal Server Error");
    };
    let secrets: Vec<String> = std::iter::once(first)
        .chain(
            hook.verify.secrets[1..]
                .iter()
                .filter_map(|name| read(name)),
        )
        .collect();
    let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let verified = match hook.verify.kind {
        VerifyKind::Stripe => crate::verify_stripe(
            headers.get("stripe-signature")?.as_deref(),
            &body,
            &secrets,
            now_secs(),
        ),
        VerifyKind::Hmac(header) => {
            crate::verify_hmac(headers.get(header)?.as_deref(), &body, &secrets)
        }
    };
    if let Err(reason) = verified {
        // The reason is not returned to the sender (gives no clues). The body is not logged either
        console_warn!(
            "webhook {path}: signature refused ({reason:?}), {} bytes",
            body.len()
        );
        return plain(400, "Bad Request");
    }
    let ctx = context::Webhook::new(deps);
    match (hook.handle)(ctx, WebhookBody(body)).await {
        Ok(()) => Ok(Response::empty()?.with_headers(write_headers()?)),
        Err(reject) => reject_response(path, reject),
    }
}

/// The time (milliseconds) the Shared Renderer produced a file that is the same for everyone. Read only by the Gate, never passed to the browser.
const SHARED_RENDERER_MADE_AT: &str = "x-hermet-shared-renderer-made-at";

/// A file that is the same for everyone (a `File` at `shared(…)`). Passes the Range (single, without If-Range) to the Shared Renderer and lets the cache slice it.
/// Headers are reset here. If the Shared Renderer's Content-Type is not identical to one on the `FileKind` allow list, it is not returned.
async fn public_file(
    app: &App,
    req: &Request,
    env: &Env,
    ctx: &Context,
    path: &str,
) -> Result<Response> {
    let headers = req.headers();
    let head = req.method() == Method::Head;
    // Range is used only for a single range, without If-Range, on GET (HEAD answers the whole size)
    let range = crate::range_for_method(
        !head,
        crate::single_range(crate::usable_range(
            headers.get("range")?,
            headers.get("if-range")?.as_deref(),
        )),
    );
    // Cached under the Worker's version: a deploy starts empty
    let Some(version) = worker_version(env) else {
        return version_missing(path);
    };
    let props = crate::cache::shared_renderer_props(&version, None, None);
    let mut shared_renderer_res =
        ask_shared_renderer(app, env, ctx, path, props, range.as_deref()).await?;
    let status = shared_renderer_res.status_code();
    let sh = shared_renderer_res.headers();
    // Headers added to every response (protection, and the state of the Shared Renderer cache)
    let base = || -> Result<Headers> {
        let h = Headers::new();
        h.set("content-security-policy", TEXT_CSP)?;
        h.set("x-content-type-options", "nosniff")?;
        if let Some(cache) = sh.get("cf-cache-status")? {
            h.set("x-hermet-shared-renderer-cache", &cache)?;
        }
        if let Some(cc) = sh.get("cache-control")? {
            h.set("x-hermet-shared-renderer-cache-control", &cc)?;
        }
        Ok(h)
    };
    // A 416 has the same shape whether the cache returned it or it was sliced here from the whole (text/plain, no-cache, Content-Range only).
    // The type, cache lifetime, and Content-Disposition meant for successful responses are not added (fixed 2026-11-20 after review)
    let not_satisfiable = |content_range: Option<String>| -> Result<Response> {
        let h = base()?;
        h.set("content-type", "text/plain; charset=utf-8")?;
        h.set("cache-control", "no-cache")?;
        if let Some(cr) = content_range {
            h.set("content-range", &cr)?;
        }
        Ok(Response::empty()?.with_status(416).with_headers(h))
    };
    if status == 416 {
        return not_satisfiable(sh.get("content-range")?);
    }
    let out = base()?;
    if status != 200 && status != 206 {
        out.set("content-type", "text/plain; charset=utf-8")?;
        out.set("cache-control", "no-cache")?;
        let body = if head {
            Vec::new()
        } else {
            shared_renderer_res.bytes().await?
        };
        return Ok(Response::from_bytes(body)?
            .with_status(status)
            .with_headers(out));
    }
    let content_type = sh.get("content-type")?.unwrap_or_default();
    let Some(kind) = FileKind::from_content_type(&content_type) else {
        console_error!("{path}: the Shared Renderer Content-Type is not on the file kind allowlist ({content_type:?})");
        return plain(500, "Internal Server Error");
    };
    out.set("content-type", kind.content_type())?;
    out.set("accept-ranges", "bytes")?;
    // The browser gets the shorter of the Shared Renderer cache's remaining time and 1 hour (an old version never outlives the Shared Renderer's expiry)
    let age = crate::shared_renderer_age_secs(
        sh.get("age")?.as_deref(),
        sh.get(SHARED_RENDERER_MADE_AT)?.as_deref(),
        now_ms(),
    );
    out.set(
        "cache-control",
        &crate::public_file_browser_cache(sh.get("cache-control")?.as_deref(), age),
    )?;
    if let Some(cd) = sh.get("content-disposition")? {
        out.set("content-disposition", &cd)?;
    }
    let length: Option<u64> = sh.get("content-length")?.and_then(|v| v.parse().ok());
    if status == 206 {
        // The cache sliced it
        if let Some(cr) = sh.get("content-range")? {
            out.set("content-range", &cr)?;
        }
        if let Some(n) = length {
            out.set("content-length", &n.to_string())?;
        }
        if head {
            return Ok(Response::empty()?.with_status(206).with_headers(out));
        }
        let stream = shared_renderer_res.stream()?;
        return match length {
            Some(n) => Ok(fixed_length(stream, n)?.with_status(206).with_headers(out)),
            None => Ok(Response::from_stream(stream)?
                .with_status(206)
                .with_headers(out)),
        };
    }
    // The whole file (200) arrived. If a Range was requested but the cache did not slice it (local setups that bypass the cache, etc.), slice it here
    // The size is unknown (the Shared Renderer always sets Content-Length, so this normally does not happen). For HEAD, the body is not streamed
    let Some(size) = length else {
        if head {
            return Ok(Response::empty()?.with_headers(out));
        }
        return Ok(Response::from_stream(shared_renderer_res.stream()?)?.with_headers(out));
    };
    match range
        .as_deref()
        .map(|r| crate::parse_range(Some(r), size))
        .unwrap_or(ByteRange::Full)
    {
        ByteRange::Unsatisfiable => not_satisfiable(Some(format!("bytes */{size}"))),
        ByteRange::Part { start, end } => {
            out.set("content-range", &format!("bytes {start}-{end}/{size}"))?;
            out.set("content-length", &(end - start + 1).to_string())?;
            if head {
                return Ok(Response::empty()?.with_status(206).with_headers(out));
            }
            let source = shared_renderer_res.stream()?;
            let sliced = futures_util::stream::unfold(
                (source, 0u64, false),
                move |(mut s, mut pos, done)| async move {
                    if done {
                        return None;
                    }
                    loop {
                        match s.next().await {
                            None => return None,
                            Some(Err(e)) => return Some((Err(e), (s, pos, true))),
                            Some(Ok(chunk)) => {
                                let len = chunk.len() as u64;
                                let from = start.saturating_sub(pos).min(len);
                                let to = (end + 1).saturating_sub(pos).min(len);
                                pos += len;
                                let finished = pos > end;
                                if to > from {
                                    return Some((
                                        Ok(chunk[from as usize..to as usize].to_vec()),
                                        (s, pos, finished),
                                    ));
                                }
                                if finished {
                                    return None;
                                }
                            }
                        }
                    }
                },
            );
            Ok(fixed_length(sliced, end - start + 1)?
                .with_status(206)
                .with_headers(out))
        }
        ByteRange::Full => {
            out.set("content-length", &size.to_string())?;
            if head {
                return Ok(Response::empty()?.with_headers(out));
            }
            Ok(fixed_length(shared_renderer_res.stream()?, size)?.with_headers(out))
        }
    }
}

/// Asks a Rate Limiting binding whether a call under `key` passes.
///
/// `Err`: the Worker has no Rate Limiting binding of this name (a misspelled plain name, a binding of another kind).
/// That is a mistake in the site, not a failure of the brake, and must not let every request pass unnoticed.
/// A binding that is there and fails to answer is another matter: a brake is best effort, so the call passes and the
/// error is logged.
async fn brake_passes(env: &Env, binding: &str, key: &str) -> Result<bool> {
    let limiter = env.rate_limiter(binding).map_err(|e| {
        Error::RustError(format!(
            "{binding} is not a Rate Limiting binding of this Worker ({e})"
        ))
    })?;
    match limiter.limit(key.to_string()).await {
        Ok(outcome) => Ok(outcome.success),
        Err(e) => {
            console_error!(
                "the Rate Limiting binding {binding} did not answer, so the call passes: {e}"
            );
            Ok(true)
        }
    }
}

/// Whether any of a route's limits is counted per client, and so needs the session (the user's ID) and the connecting IP.
pub(crate) fn limits_by_client(limits: &[crate::Limit]) -> bool {
    limits
        .iter()
        .any(|l| l.kept_for() == crate::LimitFor::Client)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExactLimitStatement {
    Take {
        period: u64,
        window: u64,
        key_hash: String,
        limit: u32,
    },
    Sweep {
        period: u64,
        oldest_kept: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExactLimitPlan {
    Immediate(Vec<Option<u32>>),
    Batch {
        seconds_left: u32,
        statements: Vec<ExactLimitStatement>,
    },
}

const EXACT_LIMIT_SWEEP_TRACKER_CAP: usize = 64;

/// Tracks the highest `oldest_kept` window swept per `(db_name, period)` within one Worker isolate (up to
/// `EXACT_LIMIT_SWEEP_TRACKER_CAP` entries, FIFO-evicted) so `LIMITS_SWEEP_SQL` is skipped for the rest of a
/// window once a sweep succeeds instead of running on every exact rate limit batch.
struct ExactLimitSweepTracker {
    entries: Vec<((&'static str, u64), u64)>,
}

impl ExactLimitSweepTracker {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    fn needs_sweep(&self, db_name: &'static str, period: u64, oldest_kept: u64) -> bool {
        if oldest_kept == 0 {
            return false;
        }
        match self
            .entries
            .iter()
            .find(|(key, _)| *key == (db_name, period))
        {
            Some((_, last_swept)) => oldest_kept > *last_swept,
            None => true,
        }
    }

    fn record_sweep(&mut self, db_name: &'static str, period: u64, oldest_kept: u64) {
        if oldest_kept == 0 {
            return;
        }
        if let Some((_, last_swept)) = self
            .entries
            .iter_mut()
            .find(|(key, _)| *key == (db_name, period))
        {
            *last_swept = (*last_swept).max(oldest_kept);
            return;
        }
        if self.entries.len() >= EXACT_LIMIT_SWEEP_TRACKER_CAP {
            self.entries.remove(0);
        }
        self.entries.push(((db_name, period), oldest_kept));
    }
}

thread_local! {
    static EXACT_LIMIT_SWEEPS: std::cell::RefCell<ExactLimitSweepTracker> = const { std::cell::RefCell::new(ExactLimitSweepTracker::new()) };
}

/// Plans the D1 statements for [`exact_passes_many`]: short-circuits empty keys or a zero limit without touching D1,
/// otherwise emits one `LIMITS_TAKE_SQL` per key in order and appends a trailing `LIMITS_SWEEP_SQL` only when
/// `include_sweep` is true and `oldest_kept > 0`.
fn plan_exact_passes_many(
    now: u64,
    exact: crate::Exact,
    source: crate::limit::Source,
    keys: &[&str],
    include_sweep: bool,
) -> ExactLimitPlan {
    if keys.is_empty() {
        return ExactLimitPlan::Immediate(Vec::new());
    }
    let at = crate::ExactWindow::at(now, exact.per());
    if exact.limit() == 0 {
        return ExactLimitPlan::Immediate(vec![Some(at.seconds_left); keys.len()]);
    }
    let oldest_kept = at.oldest_kept();
    let should_sweep = include_sweep && oldest_kept > 0;
    let mut statements = Vec::with_capacity(keys.len() + usize::from(should_sweep));
    for key in keys {
        statements.push(ExactLimitStatement::Take {
            period: at.period,
            window: at.window,
            key_hash: source.hash(key),
            limit: exact.limit(),
        });
    }
    if should_sweep {
        statements.push(ExactLimitStatement::Sweep {
            period: at.period,
            oldest_kept,
        });
    }
    ExactLimitPlan::Batch {
        seconds_left: at.seconds_left,
        statements,
    }
}

/// Takes one place of an exact limit for each key in `keys`, in the limit's D1, in one batch, appending a trailing
/// sweep of old windows once per `(db, period, oldest_kept)` rollover in this isolate after a sweep succeeds
/// (concurrent rollover requests or FIFO eviction past 64 `(db, period)` entries may each include an idempotent sweep).
///
/// Each entry in the returned vector corresponds to the key at the same index: `None` when within the limit,
/// `Some(seconds)` when the window's number is used up (with the seconds to the window's end). `Err`: D1 did not do it
/// (no such binding, no table, an error of the database).
async fn exact_passes_many(
    env: &Env,
    exact: crate::Exact,
    source: crate::limit::Source,
    keys: &[&str],
    now: u64,
) -> Result<Vec<Option<u32>>> {
    #[derive(serde::Deserialize)]
    struct Taken {
        #[allow(dead_code)]
        count: u32,
    }
    let at = crate::ExactWindow::at(now, exact.per());
    let db_name = exact.db().name();
    let oldest_kept = at.oldest_kept();
    let include_sweep = EXACT_LIMIT_SWEEPS.with(|tracker| {
        tracker
            .borrow()
            .needs_sweep(db_name, at.period, oldest_kept)
    });
    let (seconds_left, plan) = match plan_exact_passes_many(now, exact, source, keys, include_sweep)
    {
        ExactLimitPlan::Immediate(outcomes) => return Ok(outcomes),
        ExactLimitPlan::Batch {
            seconds_left,
            statements,
        } => (seconds_left, statements),
    };
    let db = env.d1(db_name).map_err(|e| {
        Error::RustError(format!(
            "{db_name} is not a D1 binding of this Worker ({e})"
        ))
    })?;
    // The numbers are far below 2^53, so they are exact as JS numbers
    let mut statements = Vec::with_capacity(plan.len());
    for stmt in plan {
        let prepared = match stmt {
            ExactLimitStatement::Take {
                period,
                window,
                key_hash,
                limit,
            } => db.prepare(crate::LIMITS_TAKE_SQL).bind(&[
                JsValue::from(period as f64),
                JsValue::from(window as f64),
                JsValue::from(key_hash),
                JsValue::from(limit),
            ])?,
            ExactLimitStatement::Sweep {
                period,
                oldest_kept,
            } => db.prepare(crate::LIMITS_SWEEP_SQL).bind(&[
                JsValue::from(period as f64),
                JsValue::from(oldest_kept as f64),
            ])?,
        };
        statements.push(prepared);
    }
    let results = db.batch(statements).await.map_err(|e| Error::RustError(format!("{e} (the table hermet_limits comes from the site's migrations: hermet::LIMITS_TABLE_SQL)")))?;
    if results.len() < keys.len() {
        return Err(Error::RustError("D1 answered nothing".to_string()));
    }
    if include_sweep && results.len() > keys.len() {
        EXACT_LIMIT_SWEEPS.with(|tracker| {
            tracker
                .borrow_mut()
                .record_sweep(db_name, at.period, oldest_kept)
        });
    }
    let mut outcomes = Vec::with_capacity(keys.len());
    for result in results.iter().take(keys.len()) {
        let taken: Vec<Taken> = result.results()?;
        outcomes.push(if taken.is_empty() {
            Some(seconds_left)
        } else {
            None
        });
    }
    Ok(outcomes)
}

/// Takes one place of an exact limit for a call under `key`, in the limit's D1.
///
/// `Ok(None)`: the call is within the limit. `Ok(Some(seconds))`: the window's number is used up, with the seconds to
/// the window's end. `Err`: D1 did not do it (no such binding, no table, an error of the database). The caller refuses
/// the request then: a limit that cannot be counted must not let everything pass.
///
/// When a window rollover has not yet been swept by this isolate, the take and the removal of old windows go in one
/// batch; subsequent calls in the same window run only the take. The key is stored as its SHA-256.
async fn exact_passes(
    env: &Env,
    exact: crate::Exact,
    source: crate::limit::Source,
    key: &str,
) -> Result<Option<u32>> {
    exact_passes_at(env, exact, source, key, now_secs()).await
}

async fn exact_passes_at(
    env: &Env,
    exact: crate::Exact,
    source: crate::limit::Source,
    key: &str,
    now: u64,
) -> Result<Option<u32>> {
    exact_passes_many(env, exact, source, &[key], now)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| Error::RustError("D1 answered nothing".to_string()))
}

/// The limits declared on a form or an API (`Form::limit`, `Api::limit`), in the order written. `Some`: over a limit, with
/// the 429 to answer (with `Retry-After` for an exact limit, whose window's end is known); or the limit cannot be
/// applied, with a 500 for a brake that names a binding the Worker does not have and a 503 for an exact limit whose
/// count D1 did not take (the reason goes to the log). `method` is the route's (`GET` for a HEAD too), and `route` its path
/// as it is registered (`/audio/{id}`), which the count is kept under: never the path of the request. `user` is who a count
/// per client is kept for: the session's user, or at `cloudflare_access(…)` the person's subject.
pub(crate) async fn refuse_by_limit(
    env: &Env,
    method: &str,
    route: &str,
    limits: &[crate::Limit],
    user: Option<&str>,
    ip: Option<&str>,
) -> Result<Option<Response>> {
    // Exact limits that share a row are one check: a request is counted once
    for limit in &crate::combined_limits(limits) {
        let key = crate::limit_key(method, route, limit.kept_for(), user, ip);
        // The key is not logged: it holds the user's ID or the IP
        match limit.counted() {
            crate::Counted::Brake(binding) => match brake_passes(env, binding.name(), &key).await {
                Ok(true) => {}
                Ok(false) => {
                    console_warn!(
                        "{method} {route}: over the limit of {}; 429",
                        binding.name()
                    );
                    return reject_response(route, Reject::TooManyRequests).map(Some);
                }
                Err(e) => {
                    console_error!(
                        "{method} {route}: the declared limit cannot be applied: {e}; 500"
                    );
                    return plain(500, "Internal Server Error").map(Some);
                }
            },
            crate::Counted::Exact(exact) => {
                match exact_passes(env, exact, crate::limit::Source::Route, &key).await {
                    Ok(None) => {}
                    Ok(Some(seconds)) => {
                        console_warn!(
                            "{method} {route}: over the exact limit of {} per {} s in {}; 429",
                            exact.limit(),
                            exact.per().seconds(),
                            exact.db().name()
                        );
                        return reject_response(route, Reject::RetryAfter(seconds)).map(Some);
                    }
                    Err(e) => {
                        console_error!(
                            "{method} {route}: the exact limit in {} cannot be counted: {e}; 503",
                            exact.db().name()
                        );
                        return reject_response(route, Reject::Unavailable).map(Some);
                    }
                }
            }
        }
    }
    Ok(None)
}

/// The response when a handler refuses. Details go only to the log.
pub(crate) fn reject_response(path: &str, reject: Reject) -> Result<Response> {
    if let Reject::Internal(e) = &reject {
        console_error!("{path}: {e}");
    }
    let message = match reject.status() {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let headers = write_headers()?;
    headers.set("content-type", "text/plain; charset=utf-8")?;
    if let Reject::RetryAfter(seconds) = reject {
        headers.set("retry-after", &seconds.to_string())?;
    }
    Ok(Response::ok(message)?
        .with_status(reject.status())
        .with_headers(headers))
}

/// `only_for` on a form or an API: a guest gets 401 and a member type not in the list 403, status codes only (as
/// at `logged_in(…)`). `None` when the request may go on to the handler.
///
/// A manifest that can never let anyone in is a mistake in the site, not a refusal: `only_for` without `App::sessions`
/// (every request would be a guest) or with an empty list answers 500, with the reason in the log.
///
/// `guest_to`: for a form on a site with a login page, where to send a guest instead of the 401 (the login page, with the
/// page the form was on in `next`): a form is a navigation, and a bare 401 would leave the visitor with no way on.
pub(crate) fn refuse_by_member(
    app: &App,
    path: &str,
    only_for: Option<&[Member]>,
    session: Option<&Session>,
    guest_to: Option<String>,
) -> Result<Option<Response>> {
    if let Some(mistake) = only_for_mistake_response(app, path, only_for)? {
        return Ok(Some(mistake));
    }
    match decide(only_for, session.map(|s| s.member)) {
        Access::Allow => Ok(None),
        Access::Login => match guest_to {
            Some(to) => {
                let headers = write_headers()?;
                set_location(&headers, &to)?;
                Ok(Some(
                    Response::empty()?.with_status(303).with_headers(headers),
                ))
            }
            None => plain(401, "Unauthorized").map(Some),
        },
        Access::Forbidden => {
            // The Origin check answers 403 too: the log tells the two apart
            console_warn!(
                "{path}: member type {} is not in only_for; 403",
                session.map_or("?", |s| s.member.name())
            );
            plain(403, "Forbidden").map(Some)
        }
    }
}

/// 500 for an `only_for` that can let no one in (`crate::only_for_mistake`), with the reason in the log. Used by pages,
/// forms and APIs alike.
fn only_for_mistake_response(
    app: &App,
    path: &str,
    only_for: Option<&[Member]>,
) -> Result<Option<Response>> {
    match crate::only_for_mistake(
        only_for,
        app.core.sessions.as_ref().map(|s| s.members.as_slice()),
    ) {
        Some(why) => {
            console_error!("{path}: only_for can let no one in ({why}); 500");
            plain(500, "Internal Server Error").map(Some)
        }
        None => Ok(None),
    }
}

/// What a request for a GET API of the Gate brings to its handler, once [`admit_get`] has let it in.
struct Admitted {
    cookie_header: Option<String>,
    /// The visitor's session. Not read where Cloudflare Access has decided
    session: Option<Session>,
    query: Query,
}

/// Who may call a GET API of the Gate.
#[derive(Clone, Copy)]
enum GetNeed<'a> {
    /// Whoever asks (a path alone)
    Nothing,
    /// A logged-in user, and with a list one of these member types (`logged_in(…)`, `only_for(…)`)
    User(Option<&'a [Member]>),
    /// This person, whom Cloudflare Access has let in (`cloudflare_access(…)`). No session stands for the person, and the
    /// handler has none to end or start: none is read
    Person(&'a crate::AccessIdentity),
}

/// The checks before the handler of every GET API of the Gate, in this order: the same origin (403), who may call it (401,
/// 403; `need`), the query (400), the declared limits (429).
/// The same function for each kind of route, so that the order is the same. `Err` is the refusal.
///
/// `path` is the request's and `route` the one in the manifest (`/audio/{id}`): a limit counts for the route, whatever the
/// values in the path are.
#[allow(clippy::too_many_arguments)]
async fn admit_get(
    app: &App,
    req: &Request,
    env: &Env,
    url: &worker::Url,
    path: &str,
    route: &str,
    need: GetNeed<'_>,
    limits: &[crate::Limit],
) -> Result<std::result::Result<Admitted, Response>> {
    let headers = req.headers();
    let site = headers.get("sec-fetch-site")?;
    let origin = headers.get("origin")?;
    if !same_origin_request(
        site.as_deref(),
        origin.as_deref(),
        &url.origin().ascii_serialization(),
    ) {
        console_warn!("cross-origin GET {path} refused: sec-fetch-site={site:?} origin={origin:?}");
        return plain(403, "Forbidden").map(Err);
    }
    // Who may call it before the query is read: a guest gets 401 whatever the query is. Without only_for the session is read
    // after the query, so a broken query costs no KV reads, as before
    let cookie_header = headers.get("cookie")?;
    let mut loaded = None;
    if let GetNeed::User(only_for) = need {
        let (_, session) =
            load_session(app.core.sessions.as_deref(), env, cookie_header.as_deref()).await?;
        if let Some(refused) = refuse_by_member(app, path, only_for, session.as_ref(), None)? {
            return Ok(Err(refused));
        }
        if session.is_none() {
            return plain(401, "Unauthorized").map(Err);
        }
        loaded = Some(session);
    }
    let Some(query) = FormData::parse(url.query().unwrap_or("")) else {
        return plain(400, "Bad Request").map(Err);
    };
    // The declared limits: after who may call it, before the handler. A HEAD is counted as the GET it stands for.
    // Limits that are all per route are applied before the session is read, as for a POST
    let by_client = limits_by_client(limits);
    if !by_client {
        if let Some(refused) = refuse_by_limit(env, "GET", route, limits, None, None).await? {
            return Ok(Err(refused));
        }
    }
    let session = match loaded {
        Some(session) => session,
        None if matches!(need, GetNeed::Person(_)) => None,
        None => {
            load_session(app.core.sessions.as_deref(), env, cookie_header.as_deref())
                .await?
                .1
        }
    };
    if by_client {
        let ip = headers.get("cf-connecting-ip")?;
        let user = match need {
            GetNeed::Person(identity) => Some(identity.subject()),
            _ => session.as_ref().map(|s| s.user.id.as_str()),
        };
        if let Some(refused) =
            refuse_by_limit(env, "GET", route, limits, user, ip.as_deref()).await?
        {
            return Ok(Err(refused));
        }
    }
    Ok(Ok(Admitted {
        cookie_header,
        session,
        query: Query(query),
    }))
}

/// A GET API at a path alone (`Api::get`; plan 12.1, stage 1 of D32). Runs only in the Gate and does not go through the Shared Renderer (never enters the cache).
/// Same origin is always checked before the handler is called. Site code cannot turn this off.
#[allow(clippy::too_many_arguments)]
async fn read(
    app: &App,
    req: Request,
    env: Env,
    url: &worker::Url,
    path: &str,
    handle: &ReadFn,
    limits: &[crate::Limit],
) -> Result<Response> {
    let head = req.method() == Method::Head;
    let mut res = read_inner(app, &req, env, url, path, handle, limits).await?;
    // Refusal responses get the same Cache-Control as success
    res.headers_mut()
        .set("cache-control", "private, no-store")?;
    // HEAD gets the same checks and the same headers, just without a body
    if head {
        return Ok(Response::empty()?
            .with_status(res.status_code())
            .with_headers(res.headers().clone()));
    }
    Ok(res)
}

#[allow(clippy::too_many_arguments)]
async fn read_inner(
    app: &App,
    req: &Request,
    env: Env,
    url: &worker::Url,
    path: &str,
    handle: &ReadFn,
    limits: &[crate::Limit],
) -> Result<Response> {
    // A path alone has no {name}: the route is the path
    let Admitted {
        cookie_header,
        session,
        query,
    } = match admit_get(app, req, &env, url, path, path, GetNeed::Nothing, limits).await? {
        Ok(admitted) => admitted,
        Err(refused) => return Ok(refused),
    };
    let deps = GetDeps {
        bindings: app.bindings(&env),
        cookie_header,
        login_url: None,
        access: None,
    };
    match in_site(app, || handle(deps, session, query)).await {
        Ok(response) => Ok(response),
        Err(reject) => reject_response(path, reject),
    }
}

/// Shared Renderer: a named entrypoint. Goes through the cache. Reads only the path from the Request.
pub async fn shared_renderer(
    app: impl std::borrow::Borrow<App>,
    req: Request,
    env: Env,
    ctx: Context,
) -> Result<Response> {
    shared_renderer_inner(app.borrow(), req, env, ctx).await
}

/// A handler's work (a form, an API), made and run in its site: on a site with languages, with the site's default
/// language for a page it renders, which is no page in a language (`InvalidPage`); as it is on a site without
/// ([`crate::locale::InSite`]). The call that makes the work is in it too: a closure may render a view before it
/// returns its future.
#[inline(always)]
fn in_site<T: 'static>(
    app: &App,
    make: impl FnOnce() -> Boxed<std::result::Result<T, Reject>>,
) -> Boxed<std::result::Result<T, Reject>> {
    #[cfg(feature = "locales")]
    if let Some(hooks) = app.core.locales {
        let default = (hooks.default_locale)();
        let work = crate::locale::in_site(default, make);
        return Box::pin(crate::locale::InSite { default, work });
    }
    let _ = app;
    make()
}

#[cfg(feature = "locales")]
/// Calls a page's `load` with its already-resolved `locale` set, and puts the language back when the call returns,
/// before the future is awaited: the call takes the language into the page's context, and into its template's
/// rendering. The future is polled in the language as well ([`crate::locale::InLanguage`]), for the views the `load`
/// renders itself. A path that is not a page in a language (what is not a page, which has none) calls it as it is.
/// `available` keeps the languages the `load` says the page is available in.
pub(crate) fn load_in_language(
    locale: Option<crate::locale::PageLocale>,
    path: &str,
    available: &std::sync::Arc<crate::locale::Available>,
    load: &LoadFn<Closed>,
    shared: Shared,
    params: RouteParams,
    member: Option<Member>,
) -> Boxed<Result<Option<Closed>>> {
    let Some(locale) = locale else {
        return load(shared, params, member);
    };
    let mut args = Some((shared, params));
    let mut loaded = None;
    crate::locale::with_page_saying(locale, path, available, &mut || {
        if let Some((shared, params)) = args.take() {
            loaded = Some(load(shared, params, member));
        }
    });
    let loaded = loaded.unwrap_or_else(|| {
        Box::pin(async { Err(Error::RustError("the page's load was not called".into())) })
    });
    // What the load renders itself (`Markup::of`) while it is awaited is in the page's language too
    crate::locale::in_language(Some(locale), loaded)
}

/// The language of a URL of a page generated at build time, and the URL without it (`/ja/posts/a` is `/posts/a`,
/// `/ja/` is `/`, `/ja` is the empty path). A URL that names no language is in the default language, on a site where
/// it has no prefix.
#[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
fn language_of_url<'a>(
    hooks: &crate::locale::LocaleHooks,
    url: &'a str,
) -> std::result::Result<(usize, &'a str), String> {
    let rest = url
        .strip_prefix('/')
        .ok_or_else(|| format!("{url:?} does not start with /"))?;
    let first = rest.split('/').next().unwrap_or("");
    if let Some(index) = (0..(hooks.count)()).find(|index| (hooks.prefix_at)(*index) == Some(first))
    {
        return Ok((index, &url[1 + first.len()..]));
    }
    let default = usize::from((hooks.default_locale)().index);
    match (hooks.prefix_at)(default) {
        None => Ok((default, url)),
        Some(_) => Err("it names no language, and every language of the site has a prefix. Write the URL in its language, with Lang::url".to_string()),
    }
}

/// A URL static generation writes for a page of the manifest, checked, before any page is rendered.
#[cfg(not(target_arch = "wasm32"))]
struct PlannedPage<'a> {
    page: &'a Page,
    path: String,
    modified: Option<String>,
    /// How the manifest named the URL, for the messages
    named: &'static str,
    params: RouteParams,
    canonical: Option<String>,
    /// The canonical URL, when it is the page's own address: the URL for the sitemap and for `hreflang`
    own: Option<String>,
    /// On a site with languages, the language it is written in (the default one for a page in no language)
    #[cfg(feature = "locales")]
    language: Option<crate::locale::PageLocale>,
    /// The path without its language, as the page's pattern takes it (no `/` at the end)
    #[cfg(feature = "locales")]
    route: String,
    /// The path without its language, as it is written
    #[cfg(feature = "locales")]
    without: String,
}

/// On a site with languages: for each page's path without a language, the languages static generation writes it in, with
/// the absolute URL of each. A URL whose page is in no language, or whose canonical URL is not its own address, is not in
/// it: search is not sent to that page.
#[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
fn alternates_of(
    planned: &[PlannedPage],
) -> std::collections::HashMap<String, Vec<(usize, String)>> {
    let mut found = std::collections::HashMap::<String, Vec<(usize, String)>>::new();
    for url in planned
        .iter()
        .filter(|url| url.page.langs != PageLangs::UNLOCALIZED)
    {
        if let (Some(language), Some(own)) = (url.language, &url.own) {
            found
                .entry(url.route.clone())
                .or_default()
                .push((usize::from(language.index), own.clone()));
        }
    }
    found
}

/// The `hreflang` links of a page whose canonical URL is `canonical`, from the languages it is written in (`urls`): each
/// language in the order of the site's declaration, then `x-default` for the default language when the page is in it.
/// None for a page in one language, for a page that is not among `urls` itself (each page of a set names itself too),
/// and when a language has two URLs for it: nothing says which one is the page.
#[cfg(feature = "locales")]
fn alternate_links<'a>(
    hooks: &crate::locale::LocaleHooks,
    urls: &'a [(usize, String)],
    canonical: Option<&str>,
) -> Vec<(&'static str, &'a str)> {
    let mut urls: Vec<(usize, &str)> = urls
        .iter()
        .map(|(index, url)| (*index, url.as_str()))
        .collect();
    urls.sort_unstable();
    let twice = urls.windows(2).any(|pair| pair[0].0 == pair[1].0);
    if urls.len() < 2 || twice || !urls.iter().any(|(_, url)| Some(*url) == canonical) {
        return Vec::new();
    }
    let default = usize::from((hooks.default_locale)().index);
    let x_default = urls
        .iter()
        .find(|(index, _)| *index == default)
        .map(|(_, url)| ("x-default", *url));
    urls.iter()
        .map(|(index, url)| ((hooks.locale_at)(*index).tag, *url))
        .chain(x_default)
        .collect()
}

/// A page the Shared Renderer rendered at `path`, for the languages its `load` said it is available in.
#[cfg(feature = "locales")]
#[derive(Clone, Copy)]
pub(crate) struct RenderedPage<'a> {
    hooks: &'static crate::locale::LocaleHooks,
    page: &'a Page,
    locale: crate::locale::PageLocale,
    path: &'a str,
    origin: Option<&'a str>,
    canonical: Option<&'a str>,
}

/// Writes the `hreflang` links of a page rendered on request into its HTML, from the languages its `load` said it is
/// available in, with the rules of a generated page ([`alternate_links`]). Languages that cannot be right write no link,
/// and the log says why: the page itself is served as it is.
#[cfg(feature = "locales")]
pub(crate) fn name_languages(
    at: RenderedPage,
    said: &crate::locale::Said,
    html: String,
) -> std::result::Result<String, String> {
    let urls = match available_urls(at, said) {
        Ok(urls) => urls,
        Err(why) => {
            let warning = format!("{}: no hreflang is written: {why}", at.path);
            #[cfg(target_arch = "wasm32")]
            console_warn!("{warning}");
            #[cfg(not(target_arch = "wasm32"))]
            eprintln!("{warning}");
            return Ok(html);
        }
    };
    let links = alternate_links(at.hooks, &urls, at.canonical);
    if links.is_empty() {
        return Ok(html);
    }
    Ok(hermet_syntax::insert_alternates(&html, &links)?.unwrap_or(html))
}

/// The absolute URL of a page rendered on request in each of the languages its `load` said; why, for languages that
/// cannot be right (also on a site without a public origin, so that `hermet dev` says it). Empty where the page names no
/// language: no public origin, a page marked `.unlocalized()`, and one with a canonical URL of its own (`Page::canonical`
/// is not told the language, so it names one URL for them all).
#[cfg(feature = "locales")]
fn available_urls(
    at: RenderedPage,
    said: &crate::locale::Said,
) -> std::result::Result<Vec<(usize, String)>, String> {
    if at.page.langs == PageLangs::UNLOCALIZED {
        return Ok(Vec::new());
    }
    let languages = &said.languages;
    if languages.is_empty() {
        return Err("set_available_languages was given no language. Give every language the page is available in, its own among them".to_string());
    }
    for (n, (index, tag)) in languages.iter().enumerate() {
        if languages[..n].iter().any(|(before, _)| before == index) {
            return Err(format!("set_available_languages was given {tag} twice"));
        }
        if !at.page.langs.has(*index) {
            return Err(format!("set_available_languages was given {tag}, and the page is not in {tag} (.only_in(…))"));
        }
    }
    let own = usize::from(at.locale.index);
    if !languages.iter().any(|(index, _)| *index == own) {
        return Err(format!(
            "set_available_languages was not given {}, the language of this page",
            at.locale.tag
        ));
    }
    let without = match (at.hooks.prefix_at)(own) {
        None => at.path,
        Some(prefix) => match &at.path[1 + prefix.len()..] {
            "" => "/",
            without => without,
        },
    };
    // /ja/ja of the route /{slug}: its path in the default language, /ja, is the Japanese top page. The page's own URL is
    // right, so a list of that language alone passes
    if let (true, Some(why)) = (languages.len() > 1, (said.path_refused)(without)) {
        return Err(format!(
            "the page has no path that every language can have: {why}"
        ));
    }
    let Some(origin) = at.origin.filter(|_| at.page.canonical.is_none()) else {
        return Ok(Vec::new());
    };
    Ok(languages
        .iter()
        .map(|(index, _)| {
            (
                *index,
                format!("{origin}{}", url_in_language(at.hooks, *index, without)),
            )
        })
        .collect())
}

/// On a site with languages: why a URL generated for what is in no language (a page marked `.unlocalized()`, a page
/// of a folder of Markdown) cannot be written, when its first segment is a language's prefix (`/ja/about`, `/ja`).
/// Static Assets answers a generated file before the Worker, so it would hide the pages of that language at that path.
#[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
fn generated_at_language_path(hooks: &crate::locale::LocaleHooks, url: &str) -> Option<String> {
    let first = url.trim_start_matches('/').split('/').next().unwrap_or("");
    let tag = (hooks.prefix_of)(first)?;
    Some(format!("it is at /{first}, the path of the language {tag}, though it is in no language: the generated file would be served before the pages in {tag} at that path"))
}

/// The URL of `path` (a path without a language) in the language at `index`: `/about` is `/ja/about`, and `/` is `/ja`.
#[cfg(feature = "locales")]
fn url_in_language(hooks: &crate::locale::LocaleHooks, index: usize, path: &str) -> String {
    match (hooks.prefix_at)(index) {
        None => path.to_string(),
        Some(prefix) if path == "/" => format!("/{prefix}"),
        Some(prefix) => format!("/{prefix}{path}"),
    }
}

#[cfg(feature = "locales")]
/// The redirect of a page's path without a language (`/about`) to the page in one of its languages (`/ja/about`), on a
/// site with a prefix on every language. Chosen per visitor (`Accept-Language`), so it is not cached anywhere.
fn language_redirect(url: &worker::Url, to: &str) -> Result<Response> {
    let mut at = url.clone();
    at.set_path(&public_url(crate::__base_path(), to));
    let headers = write_headers()?;
    headers.set("cache-control", "private, no-store")?;
    headers.set("vary", "accept-language")?;
    headers.set("location", at.as_str())?;
    Ok(Response::empty()?.with_status(302).with_headers(headers))
}

#[cfg(feature = "locales")]
/// What is at `path` (a path without a language) for the routing per language: a page and its languages along with the
/// matched `GetRoute` and `RouteParams`, something else that answers GET, or nothing.
pub(crate) fn found_at<'a, L: Locale>(
    app: &'a App,
    path: &str,
) -> crate::locale::Found<(GetRoute<'a>, RouteParams)> {
    match app.find_get(path) {
        Some((GetRoute::Page(page), params)) if app.in_record(page) => {
            crate::locale::Found::Listed(page.langs, (GetRoute::Page(page), params))
        }
        Some((GetRoute::Page(page), params)) => {
            crate::locale::Found::Page(page.langs, (GetRoute::Page(page), params))
        }
        Some(matched) => crate::locale::Found::Other(matched),
        // A path under where a folder of Markdown is served: its pages are in the record of languages
        #[cfg(feature = "markdown")]
        None if app.core.markdown_at.iter().any(|at| under(path, at)) => {
            crate::locale::Found::Folder
        }
        None => crate::locale::Found::Nothing,
    }
}

/// Whether `path` is at `at` (`/docs/`) or under it: `/docs`, `/docs/setup`.
#[cfg(all(feature = "locales", feature = "markdown"))]
fn under(path: &str, at: &str) -> bool {
    path.strip_prefix(at.strip_suffix('/').unwrap_or(at))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// What tells `hermet build` that this Worker answers [`hermet_syntax::MANIFEST_CHECK_PATH`] (#398), read from the built
/// Wasm before the Worker is started: one byte, the version of the check. Beside the Shared Renderer, which every Worker has.
#[cfg(target_arch = "wasm32")]
#[used]
#[unsafe(link_section = "hermet_manifest_check")]
static MANIFEST_CHECK_SECTION: [u8; 1] = [hermet_syntax::MANIFEST_CHECK_VERSION];

async fn shared_renderer_inner(
    app: &App,
    mut req: Request,
    env: Env,
    ctx: Context,
) -> Result<Response> {
    let path = req.url()?.path().to_string();
    // A purge request from the Gate. POST does not go through the cache, so this always runs.
    // This path cannot be called from outside (a named entrypoint cannot be entered from outside. V3)
    if path == PURGE_PATH {
        if req.method() != Method::Post {
            return shared_renderer_response(
                405,
                "no-store",
                shared_renderer_message("Method Not Allowed"),
                "",
            );
        }
        // An entry point only the Gate calls, but it is read the same way (413 beyond the limit)
        let Some(body) = read_limited(&mut req, BODY_LIMIT).await? else {
            return shared_renderer_response(
                413,
                "no-store",
                shared_renderer_message("Payload Too Large"),
                "",
            );
        };
        return purge_own_cache(&body).await;
    }
    // `hermet build` asks this once, in the workerd it starts for the Worker it has just built (#398): the manifest was
    // completed to call this function, and the answer says so. Like the purge, this path cannot be called from outside.
    // The value comes from a binding only that workerd has, not from the request. Without it, the path is what any
    // other path without a route is
    if path == hermet_syntax::MANIFEST_CHECK_PATH {
        if let Some(value) =
            member(&env, hermet_syntax::MANIFEST_CHECK_BINDING).and_then(|v| v.as_string())
        {
            let response = shared_renderer_typed_response(
                200,
                "no-store",
                "text/plain; charset=utf-8",
                value,
                "",
            )?;
            response.headers().set(
                hermet_syntax::MANIFEST_CHECK_SESSIONS_HEADER,
                if app.core.sessions.is_some() {
                    "1"
                } else {
                    "0"
                },
            )?;
            response.headers().set(
                hermet_syntax::MANIFEST_CHECK_PAGES_HEADER,
                &app.rendered_pages(),
            )?;
            response.headers().set(
                hermet_syntax::MANIFEST_CHECK_ENDPOINTS_HEADER,
                &app.endpoints(),
            )?;
            if !app.core.access_apps.is_empty() {
                response.headers().set(
                    hermet_syntax::MANIFEST_CHECK_ACCESS_HEADER,
                    &app.core.access_apps,
                )?;
            }
            return Ok(response);
        }
    }
    render_shared(app, path, env, ctx.props::<serde_json::Value>().ok()).await
}

/// The response the Shared Renderer returns for `path`. Called behind the cache with the props of the call, and by the
/// Gate when the Shared Renderer it reached is of another version ([`ask_shared_renderer`]). It has no part of the
/// visitor's request in either case.
async fn render_shared(
    app: &App,
    path: String,
    env: Env,
    props: Option<serde_json::Value>,
) -> Result<Response> {
    // What this call was made with, and what the Gate makes for the response about to be returned
    // (crate::cache::shared_renderer_props): the two must be the same, or the response would be cached where no later request
    // looks for it, or where another deploy would find it. They differ when the Gate is of another version of the Worker,
    // while a deploy spreads. The refusal is not stored, and the Gate renders the response itself
    let version = worker_version(&env);
    let keyed = |member: Option<&str>, kept: Option<&str>| {
        version.as_deref().is_some_and(|v| {
            crate::cache::shared_renderer_props_match(props.as_ref(), v, member, kept)
        })
    };
    let not_keyed = || {
        console_warn!("{path}: the Shared Renderer was called with props that do not name this response's cache entry ({props:?}), as the Gate of another version of the Worker does while a deploy spreads; refused, nothing stored");
        refused(shared_renderer_typed_response(
            500,
            "no-store",
            "text/plain; charset=utf-8",
            "Internal Server Error".into(),
            "",
        ))
    };
    // On a site with languages, resolve the route and locale in one pass, as the Gate resolved it
    #[cfg_attr(not(feature = "locales"), allow(unused_variables))]
    let (page, params, locale) = match resolve_get(app, &path, None)? {
        // A file that is the same for everyone. Returns the whole file with 200 (the cache handles Range)
        ResolvedGet::Matched(
            GetRoute::Cached(
                file @ CachedApi {
                    load: CachedLoad::File(load),
                    ..
                },
            ),
            params,
            _,
        ) => {
            if !keyed(None, None) {
                return not_keyed();
            }
            let tags = cache_tag_header(&path, &(file.tags)(&params));
            const PLAIN: &str = "text/plain; charset=utf-8";
            let not_found = || {
                shared_renderer_typed_response(
                    404,
                    &format!("public, max-age={}", file.not_found_ttl),
                    PLAIN,
                    "Not Found".into(),
                    &tags,
                )
            };
            let found = match load(app.shared(&env), params).await {
                Ok(Some(found)) => found,
                Ok(None) => return not_found(),
                Err(e) => {
                    console_error!("public file {path}: {e}");
                    return shared_renderer_typed_response(
                        500,
                        "no-store",
                        PLAIN,
                        "Internal Server Error".into(),
                        "",
                    );
                }
            };
            let headers = Headers::new();
            headers.set("content-type", found.kind.content_type())?;
            headers.set("cache-control", &file.cache.cache_control())?;
            // The creation time. It stays when served from the cache, so the Gate can compute the cache's remaining time
            headers.set(SHARED_RENDERER_MADE_AT, &now_ms().to_string())?;
            headers.set(
                "content-disposition",
                &crate::content_disposition(found.inline, found.filename.as_deref()),
            )?;
            if !tags.is_empty() {
                headers.set("cache-tag", &tags)?;
            }
            return match found.source {
                FileSource::Bytes(body) => {
                    headers.set("content-length", &body.len().to_string())?;
                    Ok(Response::from_bytes(body)?.with_headers(headers))
                }
                FileSource::R2 { bucket, key } => {
                    // The public entry point can read only locations declared with App::shared_r2 (keeps members-only files out of the public cache)
                    if !crate::shared_r2_allows(&app.core.shared_r2, &bucket, &key) {
                        console_error!("public file {path}: {key:?} in R2 bucket {bucket} is outside the locations declared with App::shared_r2. Not returned");
                        return shared_renderer_typed_response(
                            500,
                            "no-store",
                            PLAIN,
                            "Internal Server Error".into(),
                            "",
                        );
                    }
                    let Some(object) = env.bucket(&bucket)?.get(key).execute().await? else {
                        return not_found();
                    };
                    let size = object.size();
                    let Some(body) = object.body() else {
                        return not_found();
                    };
                    headers.set("content-length", &size.to_string())?;
                    Ok(fixed_length(body.stream()?, size)?.with_headers(headers))
                }
            };
        }
        // Public text. Chosen together with pages by the same function as the Gate (find_get)
        ResolvedGet::Matched(
            GetRoute::Cached(
                download @ CachedApi {
                    load: CachedLoad::Text(load),
                    ..
                },
            ),
            params,
            _,
        ) => {
            if !keyed(None, None) {
                return not_keyed();
            }
            let tags = cache_tag_header(&path, &(download.tags)(&params));
            const PLAIN: &str = "text/plain; charset=utf-8";
            return match load(app.shared(&env), params).await {
                Ok(Some(text)) => shared_renderer_typed_response(
                    200,
                    &download.cache.cache_control(),
                    text.kind().content_type(),
                    text.body,
                    &tags,
                ),
                Ok(None) => shared_renderer_typed_response(
                    404,
                    &format!("public, max-age={}", download.not_found_ttl),
                    PLAIN,
                    "Not Found".into(),
                    &tags,
                ),
                Err(e) => {
                    console_error!("download {path}: {e}");
                    shared_renderer_typed_response(
                        500,
                        "no-store",
                        PLAIN,
                        "Internal Server Error".into(),
                        "",
                    )
                }
            };
        }
        ResolvedGet::Matched(GetRoute::Page(page), params, locale) => (page, params, locale),
        // Per-user files are served by the Gate alone and never rendered here. The Gate asks only for what its own version
        // has, so here it is a path the Gate's version has and this one has not
        ResolvedGet::Matched(GetRoute::LoggedIn(_), _, _) | ResolvedGet::Unmatched => {
            return refused(shared_renderer_response(
                404,
                "no-store",
                shared_renderer_message("Not found"),
                "",
            ));
        }
        #[cfg(feature = "locales")]
        ResolvedGet::Redirect(_) | ResolvedGet::LocaleNotFound | ResolvedGet::Broken(_) => {
            return refused(shared_renderer_response(
                404,
                "no-store",
                shared_renderer_message("Not found"),
                "",
            ));
        }
    };
    // Shared Renderer per member type: look up the name the Gate put in ctx.props among this page's only_for.
    // If not found, do not render (the Gate has already checked, so only the Gate of another version lands here)
    let member = if page.body.per_member {
        let name = props
            .as_ref()
            .and_then(|p| p.get("member")?.as_str().map(str::to_string));
        let found = name.as_deref().and_then(|n| {
            page.only_for
                .as_ref()?
                .iter()
                .copied()
                .find(|m| m.name() == n)
        });
        let Some(found) = found else {
            console_error!(
                "{path}: a per_member page did not receive an allowed member type ({name:?})"
            );
            return refused(shared_renderer_response(
                403,
                "no-store",
                shared_renderer_message("Forbidden"),
                "",
            ));
        };
        Some(found)
    } else {
        None
    };
    if !keyed(
        member.map(|m| m.name()),
        page.kept_key(html_key(app)).as_deref(),
    ) {
        return not_keyed();
    }
    let tags = cache_tag_header(&path, &(page.tags)(&params));
    let origin = app.public_address();
    let canonical = page.canonical_url(origin.as_deref(), &path, &params);
    // On a site built with languages, the load keeps a record of {hermet:lang-field} written where no language is known
    // (a site that declares none, whose load renders a part with the field: the manifest sees the page's templates, not
    // what the load renders), from the call that makes it to its end (crate::locale::Watched)
    #[cfg(feature = "locales")]
    let available = std::sync::Arc::<crate::locale::Available>::default();
    #[cfg(feature = "locales")]
    let (loaded, field_refused) = crate::locale::watch(|| match app.core.load_in {
        None => (page.body.load)(app.shared(&env), params, member),
        Some(load_in) => load_in(
            locale,
            &path,
            &available,
            &page.body.load,
            app.shared(&env),
            params,
            member,
        ),
    })
    .await;
    #[cfg(not(feature = "locales"))]
    let loaded = (page.body.load)(app.shared(&env), params, member).await;
    match loaded {
        Ok(Some(html)) => {
            let html = html.0.into_html();
            // A page whose form sends no language: 500, not stored, so it is not cached and is noticed at once
            #[cfg(feature = "locales")]
            if field_refused {
                console_error!("{path}: {}", crate::locale::FIELD_WITHOUT_LANGUAGE);
                return shared_renderer_response(
                    500,
                    "no-store",
                    shared_renderer_message("Something went wrong"),
                    "",
                );
            }
            // Checks before returning (plan 8.1, 8.4). The closing tags are not returned (the Gate streams them after the Island fragments. D1), so the check runs on the cut HTML.
            // If placeholders (data-island) and registrations do not match, an Island stays stuck in its loading state. Unless {hermet:head} (hermet-patch, the site CSS,
            // Client Island JS) appears exactly once where it runs, Server Islands get stuck, Client Islands silently do nothing, and styles are lost.
            // If the build produced JS or CSS, pages without Islands are checked too.
            // Either way, return 500 without storing it, so the problem is noticed on the first render
            let registered: Vec<&str> = page.body.islands.iter().map(|i| i.name).collect();
            // The canonical URL goes into <head> here, so the cached page carries it (it depends only on the path)
            // A page gets the JS of a Client Island that names its element (<script for="x-…">) only when it has
            // the element: the others are taken out of its head here, so the cached page is without them
            let (html, styles_mask) = match postprocess_owned_html(
                html,
                &registered,
                crate::head(),
                app.core.generated.page_scripts,
                app.core.generated.page_styles,
                app.core.generated.lazy_head,
                canonical.as_deref(),
            ) {
                Ok(out) => out,
                Err(problem) => {
                    console_error!("{path}: {problem}");
                    return shared_renderer_response(
                        500,
                        "no-store",
                        shared_renderer_message("Something went wrong"),
                        "",
                    );
                }
            };
            // The languages the load said the page is available in go after the canonical URL, into the cached page too
            #[cfg(feature = "locales")]
            let html = match (app.core.locales, locale) {
                (Some(hooks), Some(locale)) => match available.write(
                    RenderedPage {
                        hooks,
                        page,
                        locale,
                        path: &path,
                        origin: origin.as_deref(),
                        canonical: canonical.as_deref(),
                    },
                    html,
                ) {
                    Ok(html) => html,
                    Err(problem) => {
                        console_error!("{path}: {problem}");
                        return shared_renderer_response(
                            500,
                            "no-store",
                            shared_renderer_message("Something went wrong"),
                            "",
                        );
                    }
                },
                _ => html,
            };
            let res = shared_renderer_response(200, &page.cache.cache_control(), html, &tags)?;
            if !styles_mask.is_empty() {
                res.headers()
                    .set(SHARED_RENDERER_STYLES_HEADER, &styles_mask)?;
            }
            Ok(res)
        }
        Ok(None) => shared_renderer_response(
            404,
            &format!("public, max-age={}", page.not_found_ttl),
            shared_renderer_message("Not found"),
            &tags,
        ),
        Err(e) => {
            console_error!("load {path}: {e}");
            shared_renderer_response(
                500,
                "no-store",
                shared_renderer_message("Something went wrong"),
                "",
            )
        }
    }
}

/// The Shared Renderer's refusal of a call this version of the Worker does not make: props it would not cache the response
/// under, or a path or a member type it does not have. Not the site's answer ([`SHARED_RENDERER_ANSWERED`]), and never stored.
fn refused(response: Result<Response>) -> Result<Response> {
    let response = response?;
    response.headers().delete(SHARED_RENDERER_ANSWERED)?;
    Ok(response)
}

/// Runs [`hermet_syntax::postprocess_rendered_html_with_lazy`] on an owned HTML buffer, reusing its allocation
/// via [`String::truncate`] when no edits apply (`Cow::Borrowed`) and passing `Cow::Owned` through as-is.
/// Returns `(html, styles_mask)` where `styles_mask` is the hex bitset of `styles` retained in `{hermet:head}`.
fn postprocess_owned_html(
    mut html: String,
    registered: &[&str],
    head: &str,
    scripts: &[hermet_syntax::ElementScript],
    styles: &[hermet_syntax::PageStyle],
    lazy_head: Option<hermet_syntax::LazyHead<'_>>,
    canonical: Option<&str>,
) -> std::result::Result<(String, String), String> {
    let (owned_or_len, styles_mask) = {
        let out = hermet_syntax::postprocess_rendered_html_with_lazy(
            &html, registered, head, scripts, styles, lazy_head, canonical,
        )?;
        let owned_or_len = match out.html {
            std::borrow::Cow::Borrowed(borrowed) => {
                debug_assert_eq!(borrowed.as_ptr(), html.as_ptr());
                Err(borrowed.len())
            }
            std::borrow::Cow::Owned(owned) => Ok(owned),
        };
        (owned_or_len, out.styles_mask)
    };
    let html = match owned_or_len {
        Ok(owned) => owned,
        Err(len) => {
            html.truncate(len);
            html
        }
    };
    Ok((html, styles_mask))
}

fn shared_renderer_message(message: &str) -> String {
    format!("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{message}</title></head><body><main><h1>{message}</h1></main>\n")
}

/// The Shared Renderer response is built only here. Site code has no way to add headers (Set-Cookie, etc.) (plan 7.1).
fn shared_renderer_response(
    status: u16,
    cache_control: &str,
    html: String,
    cache_tag: &str,
) -> Result<Response> {
    shared_renderer_typed_response(
        status,
        cache_control,
        "text/html; charset=utf-8",
        html,
        cache_tag,
    )
}

fn shared_renderer_typed_response(
    status: u16,
    cache_control: &str,
    content_type: &str,
    body: String,
    cache_tag: &str,
) -> Result<Response> {
    let headers = Headers::new();
    headers.set("content-type", content_type)?;
    headers.set("cache-control", cache_control)?;
    if !cache_tag.is_empty() {
        headers.set("cache-tag", cache_tag)?;
    }
    if status != 200 {
        headers.set(SHARED_RENDERER_ANSWERED, "1")?;
    }
    Ok(Response::ok(body)?
        .with_status(status)
        .with_headers(headers))
}

/// The Shared Renderer clears its own cache with `cache.purge()`. The body is `{"tags":[…],"pathPrefixes":[…]}`.
async fn purge_own_cache(body: &str) -> Result<Response> {
    use worker::js_sys::{Function, Promise, Reflect, JSON};
    let json = |text: String| {
        let headers = Headers::new();
        headers.set("content-type", "application/json")?;
        headers.set("cache-control", "no-store")?;
        Ok(Response::ok(text)?.with_headers(headers))
    };
    let cache = CF_CACHE.with(JsValue::clone);
    let purge = if cache.is_object() {
        Reflect::get(&cache, &"purge".into())?
    } else {
        JsValue::UNDEFINED
    };
    let Ok(purge) = purge.dyn_into::<Function>() else {
        // Local wrangler dev has an empty cache object with no purge
        return json("{\"available\":false}".to_string());
    };
    let options =
        JSON::parse(body).map_err(|_| Error::RustError("cannot parse the purge body".into()))?;
    let promise: Promise = purge
        .call1(&cache, &options)?
        .dyn_into()
        .map_err(|_| Error::RustError("cache.purge did not return a Promise".into()))?;
    let result = wasm_bindgen_futures::JsFuture::from(promise).await?;
    json(JSON::stringify(&result)?.as_string().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    static GENERATED: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: None,
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    /// The Shared Renderer writes the section that says it answers the check of the manifest (#398) under the name `hermet build`
    /// reads it by, with the version of the check; the check's path is one the Gate never serves (it starts with `/__hermet/`,
    /// which no route may)
    #[test]
    fn the_check_of_the_manifest_is_where_hermet_build_looks() {
        let source = include_str!("runtime.rs");
        assert!(source.contains(&format!("#[unsafe(link_section = \"{}\")]\nstatic MANIFEST_CHECK_SECTION: [u8; 1] = [hermet_syntax::MANIFEST_CHECK_VERSION];", hermet_syntax::MANIFEST_CHECK_SECTION)));
        assert_eq!(hermet_syntax::MANIFEST_CHECK_VERSION, 2);
        assert!(hermet_syntax::MANIFEST_CHECK_PATH.starts_with("/__hermet/"));
    }

    /// `generated!()` names the public files of a build in the section where the commands look for them (Issue #495)
    #[test]
    fn the_public_files_are_named_where_hermet_build_looks() {
        assert!(include_str!("lib.rs").contains(&format!(
            "#[unsafe(link_section = \"{}\")]\n            static FILES",
            hermet_syntax::PUBLIC_FILES_SECTION
        )));
    }

    /// A page per member type given as a `load` function, put in the site's layout with `.layout(f)` before or after
    /// `.only_for(…)`: the page and the layout are rendered with the member type of the request, and the page is still
    /// one per member type. Without a member type the load is not called (the Gate always gives one to such a page).
    #[test]
    fn a_page_per_member_type_in_a_layout_is_rendered_for_the_member_type() {
        const REGULAR: Member = Member::new("regular");
        struct Main(String);
        impl crate::Islands for Main {}
        impl crate::Template for Main {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<p>");
                out.push_str(&self.0);
                out.push_str("</p>");
            }
        }
        struct Frame(crate::PageMarkup);
        impl crate::Islands for Frame {}
        impl crate::DocumentTemplate for Frame {}
        impl crate::Template for Frame {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<!doctype html><html><head></head><body><main>");
                crate::TextValue::write_text(&self.0, out);
                out.push_str("</main></body></html>");
            }
        }
        fn frame(main: PageMain<Main>) -> Frame {
            Frame(main.into_markup())
        }
        async fn member_page(ctx: context::MemberPage) -> crate::Result<Main> {
            Ok(Main(format!("member {}", ctx.member().name())))
        }
        async fn bundled_member(ctx: context::BundledMemberPage) -> crate::Result<Option<Main>> {
            Ok(Some(Main(format!(
                "bundled member {}",
                ctx.member().name()
            ))))
        }
        let pages = [
            (
                "member",
                Page::at("/a", member_page)
                    .layout(frame)
                    .only_for([REGULAR])
                    .cache(Cache::None),
            ),
            (
                "bundled member",
                Page::at("/b", bundled_member)
                    .layout(frame)
                    .only_for([REGULAR])
                    .until_deploy(),
            ),
            (
                "member",
                Page::at("/c", member_page)
                    .only_for([REGULAR])
                    .layout(frame)
                    .cache(Cache::Ttl(60)),
            ),
        ];
        for (text, page) in pages {
            assert!(page.body.per_member, "{text}");
            assert!(page.only_for.is_some(), "{text}");
            let shared = Shared {
                env: None,
                names: Default::default(),
            };
            let html = crate::prerender::finished((page.body.load)(
                shared.clone(),
                RouteParams::default(),
                Some(REGULAR),
            ))
            .unwrap()
            .unwrap()
            .unwrap();
            let mut out = String::new();
            crate::TextValue::write_text(&html.0, &mut out);
            assert_eq!(out, format!("<!doctype html><html><head></head><body><main><p>{text} regular</p></main></body></html>"));
            assert!(
                crate::prerender::finished((page.body.load)(shared, RouteParams::default(), None))
                    .unwrap()
                    .is_err(),
                "{text}"
            );
        }
    }

    /// `Page::at` with the kind of page on its path (#317): the closures call what their context has without naming its
    /// type, and each is rendered with what its kind gives.
    #[test]
    fn a_closure_page_receives_what_the_kind_on_its_path_gives() {
        const REGULAR: Member = Member::new("regular");
        const VIP: Member = Member::new("vip");
        struct Doc(String);
        impl crate::Islands for Doc {}
        impl crate::DocumentTemplate for Doc {}
        impl crate::Template for Doc {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str(&self.0);
            }
        }
        async fn named(ctx: context::Page) -> crate::Result<Doc> {
            Ok(Doc(format!("shared {}", ctx.params().require("id")?)))
        }
        let html = |page: &Page, member: Option<Member>| {
            let params = page
                .pattern
                .matches("/x/7")
                .expect("the path is the page's");
            let html = crate::prerender::finished((page.body.load)(
                Shared {
                    env: None,
                    names: Default::default(),
                },
                params,
                member,
            ))
            .expect("ready");
            html.map(|html| {
                html.map(|html| {
                    let mut out = String::new();
                    crate::TextValue::write_text(&html.0, &mut out);
                    out
                })
            })
        };
        let site = App::new(&GENERATED);
        let routes = site.routes();
        for page in [
            Page::at(shared("/x/{id}"), |ctx| async move {
                let _ = ctx.shared();
                Ok(Doc(format!("shared {}", ctx.params().require("id")?)))
            })
            .cache(Cache::Ttl(60)),
            Page::at(routes.shared("/x/{id}"), |ctx| async move {
                let _ = ctx.shared();
                Ok(Some(Doc(format!("shared {}", ctx.params().require("id")?))))
            })
            .cache(Cache::None),
            // A named function that takes the context of the kind, and the same function with the path alone
            Page::at(shared("/x/{id}"), named).cache(Cache::None),
            Page::at("/x/{id}", named).cache(Cache::None),
        ] {
            assert!(!page.body.per_member && page.only_for.is_none());
            assert_eq!(html(&page, None).unwrap().unwrap(), "shared 7");
        }
        for page in [
            Page::at(bundled("/x/{id}"), |ctx| async move {
                Ok(Doc(format!("bundled {}", ctx.params().require("id")?)))
            })
            .until_deploy(),
            Page::at(routes.bundled("/x/{id}"), |ctx| async move {
                Ok(ctx
                    .params()
                    .get("id")
                    .map(|id| Doc(format!("bundled {id}"))))
            })
            .cache(Cache::None),
        ] {
            assert!(!page.body.per_member);
            assert_eq!(html(&page, None).unwrap().unwrap(), "bundled 7");
        }
        for page in [
            Page::at(per_member("/x/{id}"), |ctx| async move {
                let _ = ctx.shared();
                Ok(Doc(format!(
                    "{} {}",
                    ctx.member().name(),
                    ctx.params().require("id")?
                )))
            })
            .only_for([REGULAR, VIP])
            .cache(Cache::Ttl(60)),
            Page::at(routes.per_member("/x/{id}"), |ctx| async move {
                let _ = ctx.shared();
                Ok(Doc(format!(
                    "{} {}",
                    ctx.member().name(),
                    ctx.params().require("id")?
                )))
            })
            .only_for([REGULAR, VIP])
            .cache(Cache::None),
            Page::at(per_member_bundled("/x/{id}"), |ctx| async move {
                Ok(Doc(format!(
                    "{} {}",
                    ctx.member().name(),
                    ctx.params().require("id")?
                )))
            })
            .only_for([REGULAR, VIP])
            .until_deploy(),
            Page::at(routes.per_member_bundled("/x/{id}"), |ctx| async move {
                Ok(Doc(format!(
                    "{} {}",
                    ctx.member().name(),
                    ctx.params().require("id")?
                )))
            })
            .only_for([REGULAR, VIP])
            .until_deploy(),
        ] {
            assert!(page.body.per_member);
            assert_eq!(page.only_for.as_ref().map(Vec::len), Some(2));
            assert_eq!(html(&page, Some(REGULAR)).unwrap().unwrap(), "regular 7");
            assert_eq!(html(&page, Some(VIP)).unwrap().unwrap(), "vip 7");
            assert!(
                html(&page, None).is_err(),
                "without a member type nothing is rendered"
            );
        }
    }

    #[test]
    fn closing_uses_the_stored_owner_even_when_the_cookie_is_refused() {
        let mut cookie = CookieId {
            key_number: 1,
            id: "session".into(),
            stored: true,
            tag: crate::user_tag("other"),
            logged_out: false,
            times: None,
            signed_expires_ms: None,
        };
        assert!(!cookie.bind_owner("owner"));
        assert_eq!(cookie.tag, crate::user_tag("owner"));
        assert_eq!(cookie.id, "session");

        let mut matching = CookieId {
            key_number: 1,
            id: "another".into(),
            stored: true,
            tag: crate::user_tag("owner"),
            logged_out: false,
            times: None,
            signed_expires_ms: None,
        };
        assert!(matching.bind_owner("owner"));
        assert_eq!(matching.tag, crate::user_tag("owner"));
    }

    /// A build for a mode whose Worker has Hermet's two classes tells the record of a member's connections that a
    /// session ended, with no route in the manifest as well: a room can hold the connections of a route that was
    /// taken out. Any other manifest without a route has nothing of that code
    #[test]
    fn the_two_classes_tell_the_record_without_a_route() {
        static WITH_CLASSES: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: Some(&crate::WEBSOCKET_CLASSES),
            page_styles: &[],
            lazy_head: None,
        };
        assert!(App::new(&WITH_CLASSES).core.websocket_hooks.is_some());
        assert!(App::new(&GENERATED).core.websocket_hooks.is_none());
    }

    struct LoginDoc;
    impl crate::Islands for LoginDoc {}
    impl crate::DocumentTemplate for LoginDoc {}
    impl crate::Template for LoginDoc {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str("<!doctype html><html><head></head><body></body></html>");
        }
    }
    async fn login_load() -> crate::Result<LoginDoc> {
        Ok(LoginDoc)
    }
    fn login_page(path: &str) -> Page {
        Page::at(path, login_load).until_deploy()
    }
    fn ask_refused(_typed: &str, _next: Option<&crate::LocalUrl>) -> InvalidPage {
        InvalidPage::of(&LoginDoc)
    }
    fn code_refused(_why: crate::CodeRefused) -> InvalidPage {
        InvalidPage::of(&LoginDoc)
    }
    async fn login_member(_deps: Deps, _address: String) -> std::result::Result<LoggedIn, Reject> {
        Err(Reject::Forbidden)
    }
    fn login_flow() -> EmailLogin {
        EmailLogin::new(crate::D1::binding("DB"), crate::Email::binding("MAIL"))
            .secret("LOGIN_KEY")
            .from_var("LOGIN_FROM")
            .message(|code| crate::LoginMessage::new("Your code", code.digits().to_string()))
            .member(login_member)
            .then("/account")
    }

    #[derive(serde::Deserialize)]
    struct Job {}
    async fn first_handler(_ctx: context::Queue, _job: Job) -> std::result::Result<(), Retry> {
        Ok(())
    }
    async fn second_handler(_ctx: context::Queue, _job: Job) -> std::result::Result<(), Retry> {
        Ok(())
    }
    const NOTIFY: crate::Consumer<Job> = crate::Consumer::of("NOTIFY", "site-jobs");
    const GIVEN_UP: crate::Consumer<Job> = crate::Consumer::of("GIVEN_UP", "site-dead");
    fn handler_of<T: 'static, Fut: 'static>(
        handle: fn(context::Queue, T) -> Fut,
    ) -> (std::any::TypeId, usize) {
        (
            std::any::TypeId::of::<fn(context::Queue, T) -> Fut>(),
            handle as usize,
        )
    }
    fn registry_sizes() -> (usize, usize) {
        CONSUMERS.with(|all| (all.borrow().entries.len(), all.borrow().sets.len()))
    }

    /// The consumers `hermet::queue` calls are the ones of the `App` it is given (review of #237): an `App` built
    /// later on the same thread does not get what an earlier one registered.
    #[test]
    fn an_app_has_only_the_consumers_it_registered() {
        let with = App::new(&GENERATED).consumer(NOTIFY, first_handler);
        let found = with
            .consumer_of("site-jobs")
            .map(|(consumer, handler, concurrency, _)| (consumer, handler, concurrency));
        assert_eq!(found, Some(("NOTIFY", handler_of(first_handler), 1)));
        assert!(with.consumer_of("site-dead").is_none());

        // An App without consumers, built after one that has them
        let without = App::new(&GENERATED);
        assert!(without.consumer_of("site-jobs").is_none());

        // An App with a consumer of another queue does not get the first App's queue, nor the first one this one's
        let other = App::new(&GENERATED).consumer(GIVEN_UP, second_handler);
        assert!(other.consumer_of("site-jobs").is_none());
        assert_eq!(
            other
                .consumer_of("site-dead")
                .map(|(consumer, _, concurrency, _)| (consumer, concurrency)),
            Some(("GIVEN_UP", 1))
        );
        assert!(with.consumer_of("site-dead").is_none());

        // The same consumer with another handler in another App: each App calls its own
        let replaced = App::new(&GENERATED).consumer(NOTIFY, second_handler);
        assert_eq!(
            replaced
                .consumer_of("site-jobs")
                .map(|(_, handler, _, _)| handler),
            Some(handler_of(second_handler))
        );
        assert_eq!(
            with.consumer_of("site-jobs")
                .map(|(_, handler, _, _)| handler),
            Some(handler_of(first_handler))
        );

        // Both consumers in one App, in either order
        let both = App::new(&GENERATED)
            .consumer(GIVEN_UP, second_handler)
            .consumer(NOTIFY, first_handler);
        assert_eq!(
            both.consumer_of("site-jobs")
                .map(|(_, handler, _, _)| handler),
            Some(handler_of(first_handler))
        );
        assert_eq!(
            both.consumer_of("site-dead")
                .map(|(_, handler, _, _)| handler),
            Some(handler_of(second_handler))
        );

        // Opt-in within-batch concurrency is isolated per App and does not affect the serial default
        let concurrent = App::new(&GENERATED).consumer_concurrent(NOTIFY, 6, first_handler);
        assert_eq!(
            concurrent
                .consumer_of("site-jobs")
                .map(|(_, _, concurrency, _)| concurrency),
            Some(6)
        );
        assert_eq!(
            with.consumer_of("site-jobs")
                .map(|(_, _, concurrency, _)| concurrency),
            Some(1)
        );
        assert_ne!(concurrent.core.consumers, with.core.consumers);
        let concurrent_again = App::new(&GENERATED).consumer_concurrent(NOTIFY, 6, first_handler);
        assert_eq!(concurrent_again.core.consumers, concurrent.core.consumers);
    }

    /// A site builds its manifest on every request: building the same one again adds nothing to what is kept.
    #[test]
    fn building_the_same_manifest_again_keeps_nothing_more() {
        let build = || {
            App::new(&GENERATED)
                .consumer(NOTIFY, first_handler)
                .consumer(GIVEN_UP, second_handler)
        };
        let first = build();
        let sizes = registry_sizes();
        assert_eq!(sizes, (2, 2));
        for _ in 0..100 {
            let again = build();
            assert_eq!(again.core.consumers, first.core.consumers);
        }
        assert_eq!(registry_sizes(), sizes);
    }

    #[test]
    #[should_panic(expected = "App::consumer: the consumer NOTIFY is registered twice")]
    fn a_consumer_registered_twice_in_one_app_stops_it() {
        let _ = App::new(&GENERATED)
            .consumer(NOTIFY, first_handler)
            .consumer(NOTIFY, second_handler);
    }

    /// The same for a handler registered with `consumer_concurrent`, and a consumer's handler is told apart by its
    /// type and its concurrency also when it is written the same way: `(ctx, job)` with another job.
    #[test]
    fn a_handler_is_one_entry_per_way_it_is_registered() {
        #[derive(serde::Deserialize)]
        struct Other {}
        async fn other_job(_ctx: context::Queue, _job: Other) -> std::result::Result<(), Retry> {
            Ok(())
        }
        let serial = || App::new(&GENERATED).consumer(NOTIFY, first_handler);
        let concurrent = || App::new(&GENERATED).consumer_concurrent(NOTIFY, 6, first_handler);
        let other =
            || App::new(&GENERATED).consumer(crate::Consumer::of("NOTIFY", "site-jobs"), other_job);
        let first = (
            serial().core.consumers,
            concurrent().core.consumers,
            other().core.consumers,
        );
        assert!(
            first.0 != first.1 && first.0 != first.2 && first.1 != first.2,
            "{first:?}"
        );
        assert_eq!(registry_sizes(), (3, 3));
        for _ in 0..100 {
            assert_eq!(
                (
                    serial().core.consumers,
                    concurrent().core.consumers,
                    other().core.consumers
                ),
                first
            );
        }
        assert_eq!(registry_sizes(), (3, 3));
        assert_eq!(
            other()
                .consumer_of("site-jobs")
                .map(|(_, handler, _, _)| handler),
            Some(handler_of(other_job))
        );
        assert_eq!(
            serial()
                .consumer_of("site-jobs")
                .map(|(_, handler, _, _)| handler),
            Some(handler_of(first_handler))
        );
        assert_eq!(
            concurrent()
                .consumer_of("site-jobs")
                .map(|(_, handler, concurrency, _)| (handler, concurrency)),
            Some((handler_of(first_handler), 6))
        );
    }

    #[test]
    #[should_panic(expected = "App::consumer: the consumer NOTIFY is registered twice")]
    fn a_consumer_registered_twice_with_consumer_concurrent_stops_it() {
        let _ = App::new(&GENERATED)
            .consumer_concurrent(NOTIFY, 6, first_handler)
            .consumer_concurrent(NOTIFY, 6, first_handler);
    }

    /// The same handler twice is the same mistake: the second line of the manifest does nothing
    #[test]
    #[should_panic(expected = "App::consumer: the consumer NOTIFY is registered twice")]
    fn the_same_handler_twice_for_one_consumer_stops_it_too() {
        let _ = App::new(&GENERATED)
            .consumer(NOTIFY, first_handler)
            .consumer(NOTIFY, first_handler);
    }

    #[test]
    #[should_panic(expected = "App::consumer: the consumer NOTIFY is registered twice")]
    fn mixing_consumer_and_consumer_concurrent_for_one_consumer_stops_it() {
        let _ = App::new(&GENERATED)
            .consumer(NOTIFY, first_handler)
            .consumer_concurrent(NOTIFY, 6, first_handler);
    }

    async fn receive_first(
        _ctx: context::IncomingEmail,
        _message: worker::ForwardableEmailMessage,
    ) -> std::result::Result<(), Retry> {
        Ok(())
    }
    async fn receive_second(
        _ctx: context::IncomingEmail,
        message: worker::ForwardableEmailMessage,
    ) -> std::result::Result<(), Retry> {
        message.set_reject("no");
        Ok(())
    }

    /// The handler of incoming email is the one its own `App` was given, and a manifest built on every request does not
    /// add one per request
    #[test]
    fn an_app_has_the_incoming_email_handler_it_was_given() {
        assert!(App::new(&GENERATED).core.incoming_email.is_none());
        let first = || {
            App::new(&GENERATED)
                .incoming_email(receive_first)
                .core
                .incoming_email
                .unwrap()
        };
        let second = || {
            App::new(&GENERATED)
                .incoming_email(receive_second)
                .core
                .incoming_email
                .unwrap()
        };
        // (The handlers capture nothing, so their addresses say nothing: the entries of the list do)
        let kinds = || {
            INCOMING_EMAIL.with(|all| {
                all.borrow()
                    .iter()
                    .map(|((kind, _), _)| *kind)
                    .collect::<Vec<_>>()
            })
        };
        first();
        let one = kinds();
        second();
        let both = kinds();
        assert_eq!((one.len(), both.len()), (1, 2));
        assert_eq!(both[0], one[0]);
        assert_ne!(both[0], both[1]);
        for _ in 0..100 {
            first();
            second();
        }
        assert_eq!(kinds(), both);
    }

    #[test]
    #[should_panic(expected = "App::incoming_email: one handler gets every message")]
    fn a_second_incoming_email_handler_stops_it() {
        let _ = App::new(&GENERATED)
            .incoming_email(receive_first)
            .incoming_email(receive_second);
    }

    #[test]
    #[should_panic(expected = "App::consumer_concurrent: concurrency must be at least 1")]
    fn consumer_concurrent_rejects_zero() {
        let _ = App::new(&GENERATED).consumer_concurrent(NOTIFY, 0, first_handler);
    }

    /// The login flow is a set of routes: its two pages (GET) and the form behind each (POST), at the pages' paths.
    #[test]
    fn login_forms_follow_their_own_pages_access_policy() {
        let app = App::new(&GENERATED).email_login(
            login_flow()
                .ask(login_page("/ask").cloudflare_access(STAFF), ask_refused)
                .code(login_page("/check"), code_refused),
        );
        assert!(app.core.forms[0].access.is_some());
        assert!(app.core.forms[1].access.is_none());
    }

    #[test]
    fn session_decisions_precede_the_membership_lookup() {
        assert_eq!(session_start_ms(100, None), 100);
        assert_eq!(session_start_ms(100, Some(125)), 126);
        assert_eq!(session_start_ms(100, Some(90)), 100);
        assert_eq!(code_requested_ms(700, 10), 100_000);
    }

    #[test]
    fn session_expiry_includes_the_wait_for_the_email_code() {
        let created = code_requested_ms(700, 10);
        let deadline = session_deadline(created, 86_400, 350);
        assert_eq!(deadline, 86_500);
        assert!(!crate::session_expired(
            deadline,
            created,
            86_400,
            deadline - 1
        ));
        assert!(crate::session_expired(deadline, created, 86_400, deadline));
        // Revoke and start in one handler at the very end of a second.
        let created = session_start_ms(100_999, Some(100_999));
        assert_eq!(session_deadline(created, 60, 100), 160);
    }

    #[test]
    fn logout_waits_for_a_new_key() {
        assert!(awaiting_key(2, None));
        assert!(awaiting_key(2, Some(1)));
        assert!(!awaiting_key(2, Some(2)));
        assert!(!awaiting_key(1, Some(2)));
    }

    #[test]
    fn login_send_sources_group_ipv6_and_recognize_mapped_ipv4() {
        assert_eq!(login_source(None), login_source(Some("invalid")));
        assert_eq!(
            login_source(Some("::ffff:192.0.2.1")),
            login_source(Some("192.0.2.1"))
        );
        assert_ne!(
            login_source(Some("192.0.2.1")),
            login_source(Some("192.0.2.2"))
        );
        assert_eq!(
            login_source(Some("2001:db8:1:2::1")),
            login_source(Some("2001:db8:1:2::3"))
        );
        assert_ne!(
            login_source(Some("2001:db8:1:2::1")),
            login_source(Some("2001:db8:1:3::1"))
        );
    }

    #[test]
    #[should_panic(expected = "entrance limit")]
    fn login_send_limits_require_a_form_limit() {
        let _ = App::new(&GENERATED).email_login(
            login_flow()
                .send_limits(20, 30)
                .code(login_page("/code"), code_refused)
                .ask(login_page("/"), ask_refused),
        );
    }

    #[test]
    fn a_login_flow_adds_its_two_pages_and_the_form_behind_each() {
        // The order of ask and code is free, and the top page can be the first page
        let app = App::new(&GENERATED).email_login(
            login_flow()
                .code(login_page("/login/code"), code_refused)
                .ask(login_page("/"), ask_refused),
        );
        let pages: Vec<String> = app.core.pages.iter().map(|p| p.pattern.source()).collect();
        assert_eq!(pages, ["/", "/login/code"]);
        let forms: Vec<String> = app.core.forms.iter().map(|f| f.pattern.source()).collect();
        assert_eq!(forms, ["/", "/login/code"]);
        assert_eq!(app.core.login_secrets, ["LOGIN_KEY"]);
        // The database the scheduled run removes the requests that are over from, once for two flows on it
        assert_eq!(app.core.login_dbs.len(), 1);
        let two = app.email_login(
            login_flow()
                .ask(login_page("/in"), ask_refused)
                .code(login_page("/in/code"), code_refused),
        );
        assert_eq!(two.core.login_dbs.len(), 1);
        assert!(App::new(&GENERATED).core.login_dbs.is_empty());
    }

    #[test]
    #[should_panic(expected = "has the same shape as /login, declared earlier")]
    fn a_login_page_at_a_path_that_already_has_a_page_stops() {
        let _ = App::new(&GENERATED).page(login_page("/login")).email_login(
            login_flow()
                .ask(login_page("/login"), ask_refused)
                .code(login_page("/login/code"), code_refused),
        );
    }

    #[test]
    #[should_panic(expected = "EmailLogin::code: the page at /login/code has only_for")]
    fn a_login_page_a_guest_cannot_open_stops() {
        const MEMBER: Member = Member::new("member");
        let _ = login_flow().code(login_page("/login/code").only_for([MEMBER]), code_refused);
    }

    #[test]
    #[should_panic(expected = "EmailLogin::ask: the page's path must have no {param}")]
    fn a_login_page_at_a_path_with_a_param_stops() {
        let _ = login_flow().ask(login_page("/login/{to}"), ask_refused);
    }

    #[test]
    #[should_panic(expected = "App::email_login: the EmailLogin has no secret, then")]
    fn a_login_flow_without_a_part_stops() {
        let flow = EmailLogin::new(crate::D1::binding("DB"), crate::Email::binding("MAIL"))
            .from_var("LOGIN_FROM")
            .message(|code| crate::LoginMessage::new("Your code", code.digits().to_string()))
            .member(login_member);
        let _ = App::new(&GENERATED).email_login(
            flow.ask(login_page("/login"), ask_refused)
                .code(login_page("/login/code"), code_refused),
        );
    }

    /// A login flow without a language, as sites write it (Issue #302, 6-b): the functions and the closures without types
    /// of before still compile, and a site without languages takes the flow. A flow that takes the language is the
    /// third type argument of `EmailLogin`, so the methods of a flow without one keep the types of their arguments.
    #[test]
    fn a_login_flow_takes_the_functions_and_closures_of_before() {
        let flow = EmailLogin::new(crate::D1::binding("DB"), crate::Email::binding("MAIL"))
            .secret("LOGIN_KEY")
            .from_var("LOGIN_FROM")
            .ask(login_page("/login"), |typed, next| {
                let _ = (typed.len(), next.map(|n| n.as_str().len()));
                InvalidPage::of(&LoginDoc)
            })
            .code(login_page("/login/code"), |why| {
                let _ = matches!(why, crate::CodeRefused::Wrong);
                InvalidPage::of(&LoginDoc)
            })
            .message(|code| crate::LoginMessage::new("Your code", code.digits().to_string()))
            .member(|_deps, address| async move {
                let _ = address.len();
                Err(Reject::Forbidden)
            })
            .then("/account");
        let app = App::new(&GENERATED).email_login(flow);
        assert_eq!((app.core.pages.len(), app.core.forms.len()), (2, 2));
        // The functions, and the message given before the pages
        let _ = App::new(&GENERATED).email_login(
            login_flow()
                .ask(login_page("/login"), ask_refused)
                .code(login_page("/login/code"), code_refused),
        );
        // On a site without languages, the flow sends the browser to the paths as written
        #[cfg(feature = "locales")]
        {
            let app = __erase_app(app);
            assert!(app.core.login_urls[0].0.get().is_none());
        }
    }

    /// `Page::keep_across_deploys` (Issue #165): the page is cached under the build's value, its own version and its
    /// two lengths of time; a page that did not choose it, or a build without the value, ends at the deploy.
    #[test]
    fn a_kept_page_is_cached_under_what_its_html_was_made_of() {
        const KEY: &str = "0123456789abcdef0123456789abcdef";
        let page = || Page::at("/articles/{id}", login_load).cache(Cache::Ttl(3600));
        assert_eq!(
            page().keep_across_deploys(2).kept_key(KEY).as_deref(),
            Some("0123456789abcdef0123456789abcdef.2.3600.60")
        );
        // Written before or after the other settings of the page: the same entry
        assert_eq!(
            page()
                .not_found_ttl(10)
                .keep_across_deploys(2)
                .kept_key(KEY)
                .as_deref(),
            Some("0123456789abcdef0123456789abcdef.2.3600.10")
        );
        assert_eq!(
            page()
                .keep_across_deploys(2)
                .not_found_ttl(10)
                .kept_key(KEY),
            page()
                .not_found_ttl(10)
                .keep_across_deploys(2)
                .kept_key(KEY)
        );
        // Not chosen: the page ends at the deploy (the Gate names the Worker's version)
        assert_eq!(page().kept_key(KEY), None);
        // No value from the build (a check of the code alone): nothing to tell two builds apart by, so the same
        assert_eq!(page().keep_across_deploys(2).kept_key(""), None);
        // The manifest takes it, with what runs in the Gate before the Shared Renderer (redirect_with) and a canonical URL
        let app = App::new(&GENERATED).page(
            page()
                .keep_across_deploys(1)
                .redirect_with(|_, _| Go::Stay)
                .canonical(|_| None)
                .tags(|_| vec!["articles".into()]),
        );
        assert_eq!(app.core.pages[0].kept, Some(1));
    }

    const STAFF: crate::AccessApp = crate::AccessApp::new(
        "bookstore",
        "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2",
    );

    #[test]
    #[should_panic(
        expected = "page /staff cannot be kept across deploys: it has cloudflare_access (access is restricted)"
    )]
    fn a_kept_page_with_cloudflare_access_stops() {
        let _ = App::new(&GENERATED).page(
            Page::at("/staff", login_load)
                .cache(Cache::Ttl(60))
                .keep_across_deploys(1)
                .cloudflare_access(STAFF),
        );
    }

    #[test]
    #[should_panic(expected = "it has cloudflare_access (access is restricted)")]
    fn a_generated_page_with_cloudflare_access_stops() {
        let _ = App::new(&GENERATED).page(
            Page::at("/staff", login_load)
                .prerender()
                .cloudflare_access(STAFF),
        );
    }

    /// `hermet dev` signs for the team named first, so the order is the one the manifest is written in, whatever each
    /// place is: a GET API before a page, and a page before a POST API
    #[test]
    fn the_manifest_names_its_access_applications_in_the_order_written() {
        const ELSEWHERE: crate::AccessApp = crate::AccessApp::new(
            "elsewhere",
            "0000000000000000000000000000000000000000000000000000000000000000",
        );
        let get = |app| {
            Api::get(cloudflare_access(app, "/orders/{id}"), |ctx| async move {
                Text::json(&ctx.params().require("id")?)
                    .map(Some)
                    .map_err(Reject::from)
            })
        };
        let page = |app| {
            Page::at("/staff", login_load)
                .cache(Cache::Ttl(60))
                .cloudflare_access(app)
        };
        let post = |app| {
            Api::post(cloudflare_access(app, "/price"), |ctx, _body| async move {
                Ok(Json::new(ctx.identity().subject().to_string()))
            })
        };
        let form = |app| {
            Form::at(cloudflare_access(app, "/note"), |ctx, _form| async move {
                let _ = ctx.identity();
                Err(Reject::BadRequest)
            })
        };
        let teams = |app: App| {
            app.core
                .access_apps
                .split(", ")
                .map(|named| named.split('/').next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            teams(
                App::new(&GENERATED)
                    .api(get(ELSEWHERE))
                    .page(page(STAFF))
                    .api(post(STAFF))
            ),
            ["elsewhere", "bookstore", "bookstore"]
        );
        assert_eq!(
            teams(
                App::new(&GENERATED)
                    .api(post(ELSEWHERE))
                    .page(page(STAFF))
                    .api(get(STAFF))
            ),
            ["elsewhere", "bookstore", "bookstore"]
        );
        assert_eq!(
            teams(
                App::new(&GENERATED)
                    .page(page(STAFF))
                    .api(post(ELSEWHERE))
                    .api(get(STAFF))
            ),
            ["bookstore", "elsewhere", "bookstore"]
        );
        assert_eq!(
            teams(App::new(&GENERATED).form(form(ELSEWHERE)).page(page(STAFF))),
            ["elsewhere", "bookstore"]
        );
        let app = App::new(&GENERATED)
            .page(Page::at("/", login_load).cache(Cache::Ttl(60)))
            .api(Api::get(logged_in("/me"), |ctx| async move {
                Text::json(&ctx.session().user.id).map_err(Reject::from)
            }));
        assert_eq!(app.core.access_apps, "");
    }

    #[test]
    #[should_panic(
        expected = "page /account cannot be kept across deploys: it has only_for (access is restricted)"
    )]
    fn a_kept_page_with_only_for_stops() {
        const MEMBER: Member = Member::new("member");
        // only_for written after the choice is seen too: the manifest checks the page as it arrives
        let _ = App::new(&GENERATED).page(
            Page::at("/account", login_load)
                .cache(Cache::Ttl(60))
                .keep_across_deploys(1)
                .only_for([MEMBER]),
        );
    }

    #[test]
    #[should_panic(
        expected = "page /about cannot be kept across deploys: it is cached with .until_deploy(), which ends at the deploy"
    )]
    fn a_kept_page_with_until_deploy_stops() {
        let _ = App::new(&GENERATED).page(
            Page::at("/about", login_load)
                .until_deploy()
                .keep_across_deploys(1),
        );
    }

    #[test]
    #[should_panic(
        expected = "page /now cannot be kept across deploys: it is cached with Cache::None, so nothing of it is kept"
    )]
    fn a_kept_page_with_no_cache_stops() {
        let _ = App::new(&GENERATED).page(
            Page::at("/now", login_load)
                .cache(Cache::None)
                .keep_across_deploys(1),
        );
    }

    #[test]
    #[should_panic(
        expected = "page /terms cannot be kept across deploys: it is generated at build time"
    )]
    fn a_kept_page_generated_at_build_time_stops() {
        let _ = App::new(&GENERATED).page(
            Page::at("/terms", login_load)
                .prerender()
                .keep_across_deploys(1),
        );
    }

    /// A kept page with Server Islands (Issue #222): the manifest takes it, and the page is cached under the names of
    /// its placeholders too, so a build that wires other Islands does not use HTML made for these.
    #[test]
    fn a_kept_page_with_server_islands_is_cached_under_their_names() {
        struct Part;
        impl crate::Islands for Part {}
        impl crate::EmbeddableTemplate for Part {}
        impl crate::Template for Part {
            fn __hermet_render(&self, _out: &mut String) {}
        }
        // A whole document whose template wires two Server Islands
        struct WithIslands;
        impl crate::Islands for WithIslands {
            const PLACEHOLDER_NAMES: &'static [&'static str] = &["header", "favorite"];
            fn wire<K: IslandWiring>(islands: &mut IslandRegistry<K>) {
                islands.add("header", |_ctx: context::ServerIsland| async { Ok(Part) });
                islands.add("favorite", |_ctx: context::ServerIsland| async { Ok(Part) });
            }
        }
        impl crate::DocumentTemplate for WithIslands {}
        impl crate::Template for WithIslands {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<!doctype html><html><head></head><body><div data-island=\"header\"></div><div data-island=\"favorite\"></div></body></html>");
            }
        }
        async fn load() -> crate::Result<WithIslands> {
            Ok(WithIslands)
        }
        const KEY: &str = "0123456789abcdef0123456789abcdef";
        let app = App::new(&GENERATED).page(
            Page::at("/articles/{id}", load)
                .cache(Cache::Ttl(60))
                .keep_across_deploys(1),
        );
        assert_eq!(app.core.pages[0].body.islands.len(), 2);
        // Sorted, after the build's value, the page's version and the seconds
        assert_eq!(
            app.core.pages[0].kept_key(KEY).as_deref(),
            Some("0123456789abcdef0123456789abcdef.1.60.60.favorite,header")
        );
        // The same page without the choice ends at the deploy, as before
        assert_eq!(
            Page::at("/articles/{id}", load)
                .cache(Cache::Ttl(60))
                .kept_key(KEY),
            None
        );
    }

    /// A page's canonical URL: the public origin and the path, unless the page is members-only or names its own.
    #[test]
    fn a_page_names_its_own_address_as_canonical_unless_it_says_otherwise() {
        async fn load() -> crate::Result<Doc> {
            Ok(Doc)
        }
        struct Doc;
        impl crate::Islands for Doc {}
        impl crate::DocumentTemplate for Doc {}
        impl crate::Template for Doc {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<!doctype html><html><head></head><body></body></html>");
            }
        }
        const MEMBER: Member = Member::new("member");
        let params = RouteParams::default();
        let origin = Some("https://example.com");
        let page = Page::at("/products/{id}", load).cache(Cache::Ttl(60));
        assert_eq!(
            page.canonical_url(origin, "/products/7", &params)
                .as_deref(),
            Some("https://example.com/products/7")
        );
        // No origin declared: nothing, as before
        assert_eq!(page.canonical_url(None, "/products/7", &params), None);
        // A members-only page has none; a page that names its own has that one, even with only_for
        let members = Page::at("/account", load)
            .cache(Cache::Ttl(60))
            .only_for([MEMBER]);
        assert_eq!(members.canonical_url(origin, "/account", &params), None);
        const STAFF: crate::AccessApp = crate::AccessApp::new(
            "bookstore",
            "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2",
        );
        let staff = Page::at("/staff", load)
            .cache(Cache::Ttl(60))
            .cloudflare_access(STAFF);
        assert_eq!(
            staff.canonical_url(
                Some("https://example.com"),
                "/staff",
                &RouteParams::default()
            ),
            None
        );
        let named = Page::at("/account", load)
            .cache(Cache::Ttl(60))
            .only_for([MEMBER])
            .canonical(|_| Url::local("/members"));
        assert_eq!(
            named.canonical_url(origin, "/account", &params).as_deref(),
            Some("https://example.com/members")
        );
        let fragment = Page::at("/account", load)
            .cache(Cache::Ttl(60))
            .canonical(|_| Url::fragment("top"));
        assert_eq!(fragment.canonical_url(origin, "/account", &params), None);
        let none = Page::at("/draft", load)
            .cache(Cache::Ttl(60))
            .canonical(|_| None);
        assert_eq!(none.canonical_url(origin, "/draft", &params), None);
    }

    /// The login page is the same page however `App::guest_redirect` writes its path: on it, an Island gets no login link
    /// (`GetDeps::login_url`), from the page (GET) and from the page shown again for input that was not accepted
    /// (the form's 422), which both ask `login_link` with the path of a request. A request's path that reached a
    /// route is in the Gate's form, so the path is kept in that form.
    #[test]
    fn the_login_page_gets_no_login_link_however_its_path_is_written() {
        for written in ["/login", "/login/", "/%6Cogin", "/lo%67in/"] {
            let app = App::new(&GENERATED).guest_redirect(written);
            assert_eq!(
                app.core.login.as_ref().map(Url::as_str),
                Some("/login"),
                "{written}"
            );
            // On the login page itself: no link (it was /login/?next=/login for "/login/")
            assert_eq!(app.login_link("/login", "/login"), None, "{written}");
            assert_eq!(
                app.login_link("/login", "/login?next=/members"),
                None,
                "{written}"
            );
            // On another page: the login page, in the Gate's form, with the page to come back to
            assert_eq!(
                app.login_link("/products", "/products?sort=price")
                    .as_ref()
                    .map(Url::as_str),
                Some("/login?next=/products%3Fsort%3Dprice"),
                "{written}"
            );
        }
        // A longer path keeps its own trailing-/ rule, and the root stays the root
        assert_eq!(
            App::new(&GENERATED)
                .guest_redirect("/members/login/")
                .core
                .login
                .as_ref()
                .map(Url::as_str),
            Some("/members/login")
        );
        assert_eq!(
            App::new(&GENERATED)
                .guest_redirect("/")
                .core
                .login
                .as_ref()
                .map(Url::as_str),
            Some("/")
        );
        // The earlier name still sets it
        #[allow(deprecated)]
        let earlier = App::new(&GENERATED).login("/members/login/");
        assert_eq!(
            earlier.core.login.as_ref().map(Url::as_str),
            Some("/members/login")
        );
        // Without a login page there is no link
        assert_eq!(
            App::new(&GENERATED).login_link("/products", "/products"),
            None
        );
    }

    /// On the page a form shows again for input it did not accept, the login link comes back to where the visitor is:
    /// the form's own address when a page answers there, or else the page the form was sent from. There is none when
    /// that is the login page, or cannot be known.
    #[test]
    fn the_page_shown_again_for_refused_input_links_to_login_from_where_the_visitor_is() {
        let app = App::new(&GENERATED).guest_redirect("/login");
        let origin = "https://shop.example";
        let link = |form: &str, page_at_form: bool, referer: Option<&str>| {
            app.form_login_link(form, form, page_at_form, referer, origin)
                .map(|u| u.as_str().to_string())
        };
        // The login form posted to another path than the login page: no link to the page it is on
        // (it was /login?next=/session, and GET /session answers 405)
        assert_eq!(
            link("/session", false, Some("https://shop.example/login")),
            None
        );
        assert_eq!(
            link(
                "/session",
                false,
                Some("https://shop.example/login?next=/members")
            ),
            None
        );
        assert_eq!(
            link("/session", false, Some("https://shop.example/login/#form")),
            None
        );
        // ... and sent again from the page shown for the first refusal, which the browser shows at the form's address:
        // that Referer names no page, so it gives no link (and not /login?next=/session)
        assert_eq!(
            link("/session", false, Some("https://shop.example/session")),
            None
        );
        assert_eq!(
            link(
                "/contact/send",
                false,
                Some("https://shop.example/contact/send")
            ),
            None
        );
        assert_eq!(
            link(
                "/contact/send",
                false,
                Some("https://shop.example/contact/send/?x=1#f")
            ),
            None
        );
        // The login form posted to the login page's own path, whatever the Referer
        for referer in [
            None,
            Some("https://shop.example/login"),
            Some("https://shop.example/"),
            Some("https://shop.example/products"),
        ] {
            assert_eq!(link("/login", true, referer), None, "{referer:?}");
        }
        // A form at a path with no page: back to the page it was sent from, with its query and without its fragment
        assert_eq!(
            link(
                "/contact/send",
                false,
                Some("https://shop.example/contact?topic=order#form")
            )
            .as_deref(),
            Some("/login?next=/contact%3Ftopic%3Dorder")
        );
        // A form at the path of its own page: that address, whatever the Referer. One cut down to the origin
        // (<meta name="referrer" content="origin">, a browser that trims it) does not send the visitor to the top page
        for referer in [
            None,
            Some("https://shop.example/"),
            Some("https://shop.example/contact"),
            Some("https://shop.example/products"),
            Some("https://other.example/contact"),
        ] {
            assert_eq!(
                link("/contact", true, referer).as_deref(),
                Some("/login?next=/contact"),
                "{referer:?}"
            );
        }
        // A form at a path with no page, and no Referer that says where it was sent from (none, another site's, a path
        // the login handler would refuse): the page cannot be known, so there is no link
        for referer in [
            None,
            Some("https://other.example/contact"),
            Some("https://shop.example.evil/contact"),
            Some("https://shop.example//evil.example"),
        ] {
            assert_eq!(link("/contact/send", false, referer), None, "{referer:?}");
        }
        // Without a login page there is no link
        assert_eq!(
            App::new(&GENERATED).form_login_link(
                "/contact",
                "/contact",
                true,
                Some("https://shop.example/contact"),
                origin
            ),
            None
        );

        // The same reading of the Referer sends a guest who posted an only_for form back after logging in: the form's
        // own address with no page there is not a page (the caller then uses the top page)
        let from = |form: &str, page_at_form: bool, referer: Option<&'static str>| {
            crate::form_sent_from(referer, origin, form, page_at_form)
        };
        assert_eq!(
            from(
                "/contact/send",
                false,
                Some("https://shop.example/contact?topic=order#form")
            ),
            Some("/contact?topic=order")
        );
        assert_eq!(
            from(
                "/contact/send",
                false,
                Some("https://shop.example/contact/send")
            ),
            None
        );
        assert_eq!(
            from("/contact", true, Some("https://shop.example/contact")),
            Some("/contact")
        );
        assert_eq!(from("/contact/send", false, None), None);
    }

    #[test]
    fn cached_app_builds_manifest_once_per_isolate() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static BUILD_COUNT: AtomicUsize = AtomicUsize::new(0);
        fn build_manifest() -> App {
            BUILD_COUNT.fetch_add(1, Ordering::SeqCst);
            App::new(&GENERATED)
                .page(Page::at("/", login_load).cache(Cache::Ttl(60)))
                .page(Page::at("/items/{id}", login_load).cache(Cache::Ttl(60)))
        }

        // Simulate repeated gate, shared_renderer, scheduled, and queue calls in the same isolate.
        let first = crate::cached_app!(build_manifest);
        assert_eq!(BUILD_COUNT.load(Ordering::SeqCst), 1);

        for _ in 0..10 {
            let next = crate::cached_app!(build_manifest);
            assert!(
                std::rc::Rc::ptr_eq(&first, &next),
                "each call should reuse the same Rc<App>"
            );
            assert_eq!(
                BUILD_COUNT.load(Ordering::SeqCst),
                1,
                "manifest builder must run only once per isolate"
            );
        }

        // Calling the function directly shares the exact same cached Rc<App> as the macro.
        let via_fn = cached_app(build_manifest);
        assert!(std::rc::Rc::ptr_eq(&first, &via_fn));
        assert_eq!(BUILD_COUNT.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cached_middleware_builds_once_per_isolate() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static MW_COUNT: AtomicUsize = AtomicUsize::new(0);
        fn build_middleware() -> Middleware {
            MW_COUNT.fetch_add(1, Ordering::SeqCst);
            Middleware::new()
        }

        let first = crate::cached_middleware!(build_middleware);
        assert_eq!(MW_COUNT.load(Ordering::SeqCst), 1);

        for _ in 0..10 {
            let next = crate::cached_middleware!(build_middleware);
            assert!(
                std::rc::Rc::ptr_eq(&first, &next),
                "each call should reuse the same Rc<Middleware>"
            );
            assert_eq!(
                MW_COUNT.load(Ordering::SeqCst),
                1,
                "middleware builder must run only once per isolate"
            );
        }
    }

    #[test]
    #[should_panic(expected = "has the same shape as /dup, declared earlier")]
    fn cached_app_preserves_route_validation_panics_on_cold_start() {
        fn bad_manifest() -> App {
            App::new(&GENERATED)
                .page(Page::at("/dup", login_load).cache(Cache::Ttl(60)))
                .page(Page::at("/dup", login_load).cache(Cache::Ttl(60)))
        }
        let _ = crate::cached_app!(bad_manifest);
    }

    #[test]
    fn entrypoints_accept_owned_borrowed_and_rc_app_and_middleware() {
        // Compile-time check that gate, gate_with, shared_renderer, scheduled, and queue accept
        // owned, &T, and Rc<T> for App (and Middleware in gate_with).
        #[allow(dead_code, unused_variables, unreachable_code)]
        async fn check_signatures(
            app: App,
            app_ref: &App,
            app_rc: std::rc::Rc<App>,
            mw: Middleware,
            mw_ref: &Middleware,
            mw_rc: std::rc::Rc<Middleware>,
            req: Request,
            env: Env,
            ctx: Context,
            sctx: ScheduleContext,
            batch: QueueBatch,
            message: worker::ForwardableEmailMessage,
        ) {
            if false {
                let _ = gate(app, req, env, ctx);
                return;
            }
            if false {
                let _ = gate(app_ref, req, env, ctx);
                return;
            }
            if false {
                let _ = gate(app_rc, req, env, ctx);
                return;
            }
            if false {
                let _ = gate_with(mw, app, req, env, ctx);
                return;
            }
            if false {
                let _ = gate_with(mw_ref, app_ref, req, env, ctx);
                return;
            }
            if false {
                let _ = gate_with(mw_rc, app_rc, req, env, ctx);
                return;
            }
            if false {
                let _ = shared_renderer(app, req, env, ctx);
                return;
            }
            if false {
                let _ = shared_renderer(app_ref, req, env, ctx);
                return;
            }
            if false {
                let _ = shared_renderer(app_rc, req, env, ctx);
                return;
            }
            if false {
                let _ = scheduled(app, env, sctx);
                return;
            }
            if false {
                let _ = scheduled(app_ref, env, sctx);
                return;
            }
            if false {
                let _ = scheduled(app_rc, env, sctx);
                return;
            }
            if false {
                let _ = queue(app, batch, env, ctx);
                return;
            }
            if false {
                let _ = queue(app_ref, batch, env, ctx);
                return;
            }
            if false {
                let _ = queue(app_rc, batch, env, ctx);
                return;
            }
            if false {
                let _ = incoming_email(app, message, env, ctx);
                return;
            }
            if false {
                let _ = incoming_email(app_ref, message, env, ctx);
                return;
            }
            let _ = incoming_email(app_rc, message, env, ctx);
        }
        let _ = check_signatures;
    }

    #[test]
    fn postprocess_owned_html_reuses_buffer_on_fast_path() {
        let head = r#"<link rel="stylesheet" href="/_hermet/site.css">"#;
        let original =
            format!("<!doctype html><html><head>{head}</head><body><p>Hello</p></body></html>");
        let original_ptr = original.as_ptr();
        let (out, mask) =
            postprocess_owned_html(original, &[], head, &[], &[], None, None).unwrap();
        assert_eq!(
            out,
            format!("<!doctype html><html><head>{head}</head><body><p>Hello</p>")
        );
        assert_eq!(
            out.as_ptr(),
            original_ptr,
            "expected Cow::Borrowed fast path to reuse original String buffer"
        );
        assert!(mask.is_empty());

        // When an edit applies (e.g. canonical insertion), Cow::Owned is returned as-is
        let with_canon =
            format!("<!doctype html><html><head>{head}</head><body><p>Hello</p></body></html>");
        let (out, mask) = postprocess_owned_html(
            with_canon,
            &[],
            head,
            &[],
            &[],
            None,
            Some("https://example.com/"),
        )
        .unwrap();
        assert_eq!(
            out,
            format!("<!doctype html><html><head>{head}<link rel=\"canonical\" href=\"https://example.com/\"></head><body><p>Hello</p>")
        );
        assert!(mask.is_empty());

        // Validation errors are propagated
        let missing_head =
            "<!doctype html><html><head></head><body><p>Hello</p></body></html>".to_string();
        assert!(postprocess_owned_html(missing_head, &[], head, &[], &[], None, None).is_err());
    }

    #[test]
    fn postprocess_owned_html_prunes_lazy_head_for_ssr() {
        const MAP: &str = "<script type=\"importmap\">{\"imports\":{},\"integrity\":{\"/assets/stage.1.js\":\"sha256-S=\"}}</script>";
        const LOADER: &str = "<script>(()=>{/*lazy*/})()</script>";
        const STYLE: &str = "<style>body{}</style>";
        const EAGER: &str =
            "<script type=\"module\" src=\"/assets/theme.2.js\" integrity=\"sha256-T=\"></script>";
        let head = format!("{STYLE}{MAP}{LOADER}");
        let head_with_eager = format!("{STYLE}{MAP}{LOADER}{EAGER}");

        let lazy_prunable = hermet_syntax::LazyHead {
            elements: &["x-stage"],
            loader_tag: LOADER,
            prunable_import_map_tag: Some(MAP),
        };
        let lazy_keep_map = hermet_syntax::LazyHead {
            elements: &["x-stage"],
            loader_tag: LOADER,
            prunable_import_map_tag: None,
        };

        // Static page with empty modules drops both loader and import map
        let plain =
            format!("<!doctype html><html><head>{head}</head><body><p>docs</p></body></html>");
        let (out, _) = postprocess_owned_html(
            plain.clone(),
            &[],
            &head,
            &[],
            &[],
            Some(lazy_prunable),
            None,
        )
        .unwrap();
        assert!(
            !out.contains(LOADER) && !out.contains(MAP) && out.contains(STYLE),
            "{out}"
        );

        // Static page with non-empty modules drops only loader and retains import map
        let (out_mod, _) =
            postprocess_owned_html(plain, &[], &head, &[], &[], Some(lazy_keep_map), None).unwrap();
        assert!(
            !out_mod.contains(LOADER) && out_mod.contains(MAP) && out_mod.contains(STYLE),
            "{out_mod}"
        );

        // Page with an eager <script type="module"> retains both loader and import map (reusing owned buffer)
        let with_eager = format!(
            "<!doctype html><html><head>{head_with_eager}</head><body><p>docs</p></body></html>"
        );
        let ptr_eager = with_eager.as_ptr();
        let (out_eager, _) = postprocess_owned_html(
            with_eager,
            &[],
            &head_with_eager,
            &[],
            &[],
            Some(lazy_prunable),
            None,
        )
        .unwrap();
        assert_eq!(out_eager.as_ptr(), ptr_eager);
        assert!(
            out_eager.contains(LOADER) && out_eager.contains(MAP) && out_eager.contains(EAGER),
            "{out_eager}"
        );

        // Page with data-island retains both loader and import map (reusing owned buffer)
        let with_island = format!("<!doctype html><html><head>{head}</head><body><div data-island=\"cart\"></div></body></html>");
        let ptr = with_island.as_ptr();
        let (out_island, _) = postprocess_owned_html(
            with_island,
            &["cart"],
            &head,
            &[],
            &[],
            Some(lazy_prunable),
            None,
        )
        .unwrap();
        assert_eq!(out_island.as_ptr(), ptr);
        assert!(
            out_island.contains(LOADER) && out_island.contains(MAP),
            "{out_island}"
        );

        // Page with lazy custom element retains both loader and import map (reusing owned buffer)
        let with_lazy = format!(
            "<!doctype html><html><head>{head}</head><body><x-stage></x-stage></body></html>"
        );
        let ptr_lazy = with_lazy.as_ptr();
        let (out_lazy, _) =
            postprocess_owned_html(with_lazy, &[], &head, &[], &[], Some(lazy_prunable), None)
                .unwrap();
        assert_eq!(out_lazy.as_ptr(), ptr_lazy);
        assert!(
            out_lazy.contains(LOADER) && out_lazy.contains(MAP),
            "{out_lazy}"
        );
    }

    #[test]
    #[should_panic(expected = "Page::limit: /about is prerendered")]
    fn a_prerendered_page_names_its_path_when_given_a_limit() {
        let _ = Page::at("/about", login_load)
            .prerender()
            .limit(crate::Limit::exact("DB", 2, crate::Per::Minute).per_route());
    }

    #[test]
    fn page_session_need_classifies_public_island_head_and_protected_pages() {
        const REGULAR: Member = Member::new("regular");

        struct IslandFrag;
        impl crate::Islands for IslandFrag {}
        impl crate::Template for IslandFrag {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<p>ok</p>");
            }
        }
        impl crate::EmbeddableTemplate for IslandFrag {}
        async fn island_handler(_ctx: context::ServerIsland) -> crate::Result<IslandFrag> {
            Ok(IslandFrag)
        }

        struct DocWithIsland;
        impl crate::Template for DocWithIsland {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<!doctype html><html><head></head><body><div data-island=\"cart\"></div></body></html>");
            }
        }
        impl crate::DocumentTemplate for DocWithIsland {}
        impl crate::Islands for DocWithIsland {
            fn wire<K: IslandWiring>(islands: &mut IslandRegistry<K>) {
                islands.add("cart", island_handler);
            }
        }
        async fn island_page_load() -> crate::Result<DocWithIsland> {
            Ok(DocWithIsland)
        }
        async fn per_member_load(
            _ctx: context::BundledMemberPage,
        ) -> crate::Result<Option<LoginDoc>> {
            Ok(Some(LoginDoc))
        }
        fn prefer_other(_session: Option<&Session>, _params: &RouteParams) -> Go {
            Go::Stay
        }

        // Public page without Server Islands: never needs a session lookup (GET or HEAD)
        let public_no_islands = Page::at("/about", login_load).until_deploy();
        assert_eq!(
            page_session_need(&public_no_islands, false),
            PageSessionNeed::None
        );
        assert_eq!(
            page_session_need(&public_no_islands, true),
            PageSessionNeed::None
        );

        // Public page with Server Islands: overlaps session lookup on GET, skips on HEAD
        let public_with_islands = Page::at("/products/{id}", island_page_load).until_deploy();
        assert_eq!(
            page_session_need(&public_with_islands, false),
            PageSessionNeed::ForIslands
        );
        assert_eq!(
            page_session_need(&public_with_islands, true),
            PageSessionNeed::None
        );

        let route =
            public_with_islands.limit(crate::Limit::exact("DB", 2, crate::Per::Minute).per_route());
        assert_eq!(
            page_session_need(&route, false),
            PageSessionNeed::ForIslands
        );
        assert_eq!(page_session_need(&route, true), PageSessionNeed::None);
        let client = route
            .limit(crate::Limit::exact("DB", 1, crate::Per::Hour).per_client())
            .retyped::<NoLocale>();
        assert_eq!(client.limits.len(), 2);
        assert_eq!(
            page_session_need(&client, false),
            PageSessionNeed::BeforeSharedRenderer
        );
        assert_eq!(
            page_session_need(&client, true),
            PageSessionNeed::BeforeSharedRenderer
        );

        // Protected page (only_for): always needs session before Shared Renderer (GET and HEAD)
        let only_for_page = Page::at("/members", login_load)
            .until_deploy()
            .only_for([REGULAR]);
        assert_eq!(
            page_session_need(&only_for_page, false),
            PageSessionNeed::BeforeSharedRenderer
        );
        assert_eq!(
            page_session_need(&only_for_page, true),
            PageSessionNeed::BeforeSharedRenderer
        );

        // Public page with redirect_with: always needs session before Shared Renderer (GET and HEAD)
        let redirect_page = Page::at("/products", login_load)
            .until_deploy()
            .redirect_with(prefer_other);
        assert_eq!(
            page_session_need(&redirect_page, false),
            PageSessionNeed::BeforeSharedRenderer
        );
        assert_eq!(
            page_session_need(&redirect_page, true),
            PageSessionNeed::BeforeSharedRenderer
        );

        // per_member page: always needs session before Shared Renderer (GET and HEAD)
        let per_member_page = Page::at("/offers", PageBody::per_member_bundled(per_member_load))
            .only_for([REGULAR])
            .until_deploy();
        assert_eq!(
            page_session_need(&per_member_page, false),
            PageSessionNeed::BeforeSharedRenderer
        );
        assert_eq!(
            page_session_need(&per_member_page, true),
            PageSessionNeed::BeforeSharedRenderer
        );

        // Defensive check: per_member alone (even if only_for were None) still requires BeforeSharedRenderer
        let mut per_member_only = Page::at(
            "/offers-defensive",
            PageBody::per_member_bundled(per_member_load),
        )
        .only_for([REGULAR])
        .until_deploy();
        per_member_only.only_for = None;
        assert_eq!(
            page_session_need(&per_member_only, false),
            PageSessionNeed::BeforeSharedRenderer
        );
        assert_eq!(
            page_session_need(&per_member_only, true),
            PageSessionNeed::BeforeSharedRenderer
        );
    }

    #[test]
    fn failed_island_patches_emit_island_failed_for_each_island() {
        struct Frag;
        impl crate::Islands for Frag {}
        impl crate::Template for Frag {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<p>ok</p>");
            }
        }
        impl crate::EmbeddableTemplate for Frag {}
        async fn handler(_ctx: context::ServerIsland) -> crate::Result<Frag> {
            Ok(Frag)
        }

        let mut registry = IslandRegistry::<OnPage>::with(Vec::new());
        registry.add("cart", handler);
        registry.add("recent", handler);

        let patches = failed_island_patches(&registry.islands, &[], &[], 42);
        assert_eq!(patches.len(), 2);
        let first = String::from_utf8(patches[0].as_ref().unwrap().clone()).unwrap();
        let second = String::from_utf8(patches[1].as_ref().unwrap().clone()).unwrap();
        assert_eq!(
            ISLAND_FAILED,
            r#"<p role="alert" lang="en" dir="ltr">Could not load.</p>"#
        );
        assert_eq!(first, "<hermet-patch for=\"cart\" data-ms=\"42-42\" hidden><p role=\"alert\" lang=\"en\" dir=\"ltr\">Could not load.</p><hermet-end></hermet-end></hermet-patch>\n");
        assert_eq!(second, "<hermet-patch for=\"recent\" data-ms=\"42-42\" hidden><p role=\"alert\" lang=\"en\" dir=\"ltr\">Could not load.</p><hermet-end></hermet-end></hermet-patch>\n");
    }

    #[test]
    fn postprocess_and_streaming_dedup_skip_stylesheets_already_in_head() {
        const BASE: &str = r#"<link rel="stylesheet" href="/assets/site.0000000000000000.css" integrity="sha256-BASE=">"#;
        const CARD: &str = r#"<link rel="stylesheet" href="/assets/style-components-card.1111111111111111.css" integrity="sha256-CARD=">"#;
        const BADGE: &str = r#"<link rel="stylesheet" href="/assets/style-components-badge.2222222222222222.css" integrity="sha256-BADGE=">"#;
        const HERO: &str = r#"<link rel="stylesheet" href="/assets/style-pages-hero.3333333333333333.css" integrity="sha256-HERO=">"#;
        static STYLES: &[hermet_syntax::PageStyle<'static>] = &[
            hermet_syntax::PageStyle {
                classes: &["card_111111"],
                tag: CARD,
            },
            hermet_syntax::PageStyle {
                classes: &["badge_222222"],
                tag: BADGE,
            },
            hermet_syntax::PageStyle {
                classes: &["hero_333333"],
                tag: HERO,
            },
        ];
        let head = format!("{BASE}{CARD}{BADGE}{HERO}");
        // Page shell uses card + hero (not badge) and has two Server Islands.
        let raw_shell = format!(
            "<!doctype html><html><head>{head}</head><body><div class=\"card_111111 hero_333333\"><div data-island=\"a\"></div><div data-island=\"b\"></div></div></body></html>"
        );
        let (shell, mask) =
            postprocess_owned_html(raw_shell, &["a", "b"], &head, &[], STYLES, None, None).unwrap();
        assert!(
            shell.contains(BASE)
                && shell.contains(CARD)
                && !shell.contains(BADGE)
                && shell.contains(HERO),
            "{shell}"
        );

        // Shared Renderer encodes which styles remained in <head> (card=0, hero=2).
        let seen = hermet_syntax::decode_styles_mask(&mask, STYLES.len());
        assert_eq!(seen, vec![true, false, true]);

        // Island "a" renders card + badge; Island "b" renders badge + hero.
        // Expected: "a" emits ONLY badge (skips card already in <head> so layer order is preserved);
        // "b" emits NO <link> (skips badge emitted by "a" and hero already in <head>).
        let frag_a = "<section class=\"card_111111 badge_222222\">A</section>";
        let frag_b = "<section class=\"badge_222222 hero_333333\">B</section>";
        let patch_a = format!(
            "{}<hermet-patch for=\"a\" hidden>{frag_a}<hermet-end></hermet-end></hermet-patch>\n",
            hermet_syntax::fragment_styles(frag_a, STYLES)
        );
        let patch_b = format!(
            "{}<hermet-patch for=\"b\" hidden>{frag_b}<hermet-end></hermet-end></hermet-patch>\n",
            hermet_syntax::fragment_styles(frag_b, STYLES)
        );
        let raw_patches: PatchStream = Box::pin(stream::iter(vec![
            Ok(patch_a.into_bytes()),
            Ok(patch_b.into_bytes()),
        ]));
        let mut deduped = dedup_patch_styles(raw_patches, STYLES, seen);
        let waker = futures_util::task::noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        let mut chunks = Vec::new();
        while let std::task::Poll::Ready(Some(item)) = deduped.as_mut().poll_next(&mut cx) {
            chunks.push(String::from_utf8(item.unwrap()).unwrap());
        }
        assert_eq!(chunks.len(), 2);
        let (out_a, out_b) = (&chunks[0], &chunks[1]);
        assert!(
            out_a.starts_with(BADGE),
            "island a should prepend missing badge sheet: {out_a}"
        );
        assert!(
            !out_a.contains(CARD),
            "island a must not re-link card already in <head>: {out_a}"
        );
        assert!(
            out_b.starts_with("<hermet-patch for=\"b\""),
            "island b must skip badge (from island a) and hero (in <head>): {out_b}"
        );

        // Comment cases in <head>:
        // 1. <!-- </head> --> before real stylesheet links must not truncate detection (so CARD/HERO are not re-emitted).
        // 2. <!-- {BADGE} --> inside <head> must not count BADGE as present (so island "a" still emits BADGE once).
        let commented_shell = format!(
            "<!doctype html><html><head><!-- </head> --><!-- {BADGE} -->{head}</head><body><div class=\"card_111111 hero_333333\"><div data-island=\"a\"></div><div data-island=\"b\"></div></div></body></html>"
        );
        let (shell2, mask2) =
            postprocess_owned_html(commented_shell, &["a", "b"], &head, &[], STYLES, None, None)
                .unwrap();
        let seen2 = hermet_syntax::decode_styles_mask(&mask2, STYLES.len());
        assert_eq!(seen2, vec![true, false, true]);
        let raw_patches2: PatchStream = Box::pin(stream::iter(vec![
            Ok(format!(
                "{}<hermet-patch for=\"a\" hidden>{frag_a}<hermet-end></hermet-end></hermet-patch>\n",
                hermet_syntax::fragment_styles(frag_a, STYLES)
            )
            .into_bytes()),
            Ok(format!(
                "{}<hermet-patch for=\"b\" hidden>{frag_b}<hermet-end></hermet-end></hermet-patch>\n",
                hermet_syntax::fragment_styles(frag_b, STYLES)
            )
            .into_bytes()),
        ]));
        let mut deduped2 = dedup_patch_styles(raw_patches2, STYLES, seen2);
        let mut streamed = String::new();
        while let std::task::Poll::Ready(Some(item)) = deduped2.as_mut().poll_next(&mut cx) {
            streamed.push_str(&String::from_utf8(item.unwrap()).unwrap());
        }
        // Streamed fragments must emit only BADGE once (and never re-emit CARD or HERO).
        assert_eq!(
            streamed.matches(CARD).count(),
            0,
            "CARD already in <head> must not be re-emitted: {streamed}"
        );
        assert_eq!(
            streamed.matches(HERO).count(),
            0,
            "HERO already in <head> must not be re-emitted: {streamed}"
        );
        assert_eq!(
            streamed.matches(BADGE).count(),
            1,
            "BADGE must be emitted exactly once across streamed fragments: {streamed}"
        );
        // Across the full response (excluding HTML comments), each required stylesheet appears exactly once.
        let uncommented_shell = shell2
            .replace(&format!("<!-- {BADGE} -->"), "")
            .replace("<!-- </head> -->", "");
        let full_active = format!("{uncommented_shell}{streamed}");
        for sheet in [BASE, CARD, BADGE, HERO] {
            assert_eq!(
                full_active.matches(sheet).count(),
                1,
                "expected exactly one active {sheet} in:\n{full_active}"
            );
        }
    }

    #[test]
    fn island_outcome_html_emits_alert_for_error_and_timeout() {
        assert_eq!(
            island_outcome_html(Some(Ok(Some("<p>ok</p>".to_string())))),
            Some("<p>ok</p>".to_string())
        );
        assert_eq!(island_outcome_html(Some(Ok(None))), None);
        assert_eq!(
            island_outcome_html(Some(Err(Error::RustError("boom".into())))),
            Some(r#"<p role="alert" lang="en" dir="ltr">Could not load.</p>"#.to_string())
        );
        assert_eq!(
            island_outcome_html(None),
            Some(r#"<p role="alert" lang="en" dir="ltr">Could not load.</p>"#.to_string())
        );
    }

    #[test]
    fn format_server_timing_distinguishes_pending_from_skipped_and_measured() {
        assert_eq!(
            format_server_timing(SessionTiming::Measured(0), 12, Some("HIT")),
            r#"hermet-session;dur=0, hermet-shared-renderer;dur=12;desc="HIT""#
        );
        assert_eq!(
            format_server_timing(SessionTiming::Measured(35), 12, Some("MISS")),
            r#"hermet-session;dur=35, hermet-shared-renderer;dur=12;desc="MISS""#
        );
        assert_eq!(
            format_server_timing(SessionTiming::Pending, 4, Some("HIT")),
            r#"hermet-session;desc="pending", hermet-shared-renderer;dur=4;desc="HIT""#
        );
        assert_eq!(
            format_server_timing(SessionTiming::Pending, 4, None),
            r#"hermet-session;desc="pending", hermet-shared-renderer;dur=4;desc="-""#
        );
    }

    #[test]
    fn overlap_shared_renderer_and_session_handles_kv_failure_identically_in_both_completion_orders(
    ) {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
            task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
        };

        fn noop_waker() -> Waker {
            unsafe fn clone(_: *const ()) -> RawWaker {
                RawWaker::new(std::ptr::null(), &VTABLE)
            }
            unsafe fn noop(_: *const ()) {}
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
        }

        fn drive<F: Future>(fut: F) -> F::Output {
            let waker = noop_waker();
            let mut cx = Context::from_waker(&waker);
            let mut fut = Box::pin(fut);
            for _ in 0..32 {
                if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
                    return out;
                }
            }
            panic!("test future did not complete within 32 polls");
        }

        struct YieldThen<T> {
            remaining_pending: usize,
            value: Option<T>,
        }
        impl<T> Unpin for YieldThen<T> {}
        impl<T> Future for YieldThen<T> {
            type Output = T;
            fn poll(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<T> {
                if self.remaining_pending > 0 {
                    self.remaining_pending -= 1;
                    Poll::Pending
                } else {
                    Poll::Ready(self.value.take().expect("YieldThen polled after Ready"))
                }
            }
        }

        #[derive(Clone)]
        struct FakeResponse {
            status: u16,
            html: &'static str,
        }

        struct Frag;
        impl crate::Islands for Frag {}
        impl crate::Template for Frag {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<p>ok</p>");
            }
        }
        impl crate::EmbeddableTemplate for Frag {}
        async fn handler(_ctx: context::ServerIsland) -> crate::Result<Frag> {
            Ok(Frag)
        }

        let mut registry = IslandRegistry::<OnPage>::with(Vec::new());
        registry.add("cart", handler);
        registry.add("recent", handler);
        let islands = registry.islands;

        let run_case = |shared_renderer_pending: usize,
                        session_pending: usize,
                        response: FakeResponse|
         -> (u16, SessionTiming, String, Vec<String>) {
            let islands_for_err = islands.clone();
            let logged = Rc::new(RefCell::new(Vec::<String>::new()));
            let logged_for_err = logged.clone();
            let tick = Rc::new(Cell::new(100u64));
            let tick_for_clock = tick.clone();
            let clock = move || {
                let next = tick_for_clock.get() + 10;
                tick_for_clock.set(next);
                next
            };

            let shared_renderer_fut = YieldThen {
                remaining_pending: shared_renderer_pending,
                value: Some(Ok(response)),
            };
            let session_fut: Boxed<Result<Option<Session>>> = Box::pin(YieldThen {
                remaining_pending: session_pending,
                value: Some(Err(Error::RustError("kv read failed".into()))),
            });

            let overlapped = drive(overlap_shared_renderer_and_session(
                shared_renderer_fut,
                session_fut,
                |r: &FakeResponse| r.status,
                |_session| panic!("spawn should not be called when session lookup fails"),
                move |e, elapsed| {
                    logged_for_err.borrow_mut().push(e.to_string());
                    failed_island_patches(&islands_for_err, &[], &[], elapsed)
                },
                clock,
                100,
                100,
                100,
            ))
            .expect("KV failure on ForIslands page must not abort the public page");

            let status = overlapped.shared_renderer_res.status;
            let timing = overlapped.session_timing;
            let mut body = overlapped.shared_renderer_res.html.to_string();
            let chunks: Vec<Vec<u8>> = drive(async move {
                let mut stream = overlapped.patches;
                let mut out = Vec::new();
                while let Some(chunk) = stream.next().await {
                    out.push(chunk.expect("patch stream chunk must be Ok"));
                }
                out
            });
            for chunk in chunks {
                body.push_str(&String::from_utf8(chunk).unwrap());
            }
            body.push_str(TAIL);
            let errors = logged.borrow().clone();
            (status, timing, body, errors)
        };

        // 200 response + KV error: both completion orders keep status 200, intact HTML, and ISLAND_FAILED patches before TAIL.
        let ok_response = FakeResponse {
            status: 200,
            html: "<!doctype html><html><body>public",
        };
        let (early_status, early_timing, early_body, early_errors) =
            run_case(1, 0, ok_response.clone());
        let (late_status, late_timing, late_body, late_errors) = run_case(0, 1, ok_response);

        assert_eq!(early_status, 200);
        assert_eq!(late_status, 200);
        assert!(matches!(early_timing, SessionTiming::Measured(10)));
        assert_eq!(late_timing, SessionTiming::Pending);
        assert_eq!(early_errors, vec!["kv read failed"]);
        assert_eq!(late_errors, vec!["kv read failed"]);

        let expected_cart = format!("<hermet-patch for=\"cart\" data-ms=\"10-10\" hidden>{ISLAND_FAILED}<hermet-end></hermet-end></hermet-patch>\n");
        let expected_recent = format!("<hermet-patch for=\"recent\" data-ms=\"10-10\" hidden>{ISLAND_FAILED}<hermet-end></hermet-end></hermet-patch>\n");
        assert_eq!(
            early_body,
            format!("<!doctype html><html><body>public{expected_cart}{expected_recent}{TAIL}")
        );

        let expected_cart_late = format!("<hermet-patch for=\"cart\" data-ms=\"20-20\" hidden>{ISLAND_FAILED}<hermet-end></hermet-end></hermet-patch>\n");
        let expected_recent_late = format!("<hermet-patch for=\"recent\" data-ms=\"20-20\" hidden>{ISLAND_FAILED}<hermet-end></hermet-end></hermet-patch>\n");
        assert_eq!(
            late_body,
            format!(
                "<!doctype html><html><body>public{expected_cart_late}{expected_recent_late}{TAIL}"
            )
        );

        // Non-200 response + KV error: both completion orders preserve the Shared Renderer's status and emit no failure patches before TAIL.
        let not_found = FakeResponse {
            status: 404,
            html: "<!doctype html><html><body>not found",
        };
        let (early_404_status, early_404_timing, early_404_body, early_404_errors) =
            run_case(1, 0, not_found.clone());
        let (late_404_status, late_404_timing, late_404_body, late_404_errors) =
            run_case(0, 1, not_found);

        assert_eq!(early_404_status, 404);
        assert_eq!(late_404_status, 404);
        assert!(matches!(early_404_timing, SessionTiming::Measured(10)));
        assert_eq!(late_404_timing, SessionTiming::Pending);
        assert!(early_404_errors.is_empty());
        assert!(late_404_errors.is_empty());
        assert_eq!(
            early_404_body,
            format!("<!doctype html><html><body>not found{TAIL}")
        );
        assert_eq!(
            late_404_body,
            format!("<!doctype html><html><body>not found{TAIL}")
        );
    }

    #[test]
    fn queue_batch_default_dispatch_holds_second_message_until_first_completes() {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
            task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
        };

        fn noop_waker() -> Waker {
            unsafe fn clone(_: *const ()) -> RawWaker {
                RawWaker::new(std::ptr::null(), &VTABLE)
            }
            unsafe fn noop(_: *const ()) {}
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
        }

        struct Gate {
            released: Rc<Cell<bool>>,
            waker: Rc<RefCell<Option<Waker>>>,
        }
        impl Future for Gate {
            type Output = ();
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
                if self.released.get() {
                    Poll::Ready(())
                } else {
                    *self.waker.borrow_mut() = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }

        let app = App::new(&GENERATED).consumer(NOTIFY, first_handler);
        let (_, _, default_concurrency, _) =
            app.consumer_of("site-jobs").expect("registered consumer");
        assert_eq!(default_concurrency, 1);

        let first_released = Rc::new(Cell::new(false));
        let first_waker = Rc::new(RefCell::new(None));
        let started = Rc::new(RefCell::new(Vec::new()));
        let finished = Rc::new(RefCell::new(Vec::new()));

        let mut fut = Box::pin({
            let first_released = first_released.clone();
            let first_waker = first_waker.clone();
            let started = started.clone();
            let finished = finished.clone();
            dispatch_queue_batch([0usize, 1, 2], default_concurrency, move |id| {
                let first_released = first_released.clone();
                let first_waker = first_waker.clone();
                let started = started.clone();
                let finished = finished.clone();
                async move {
                    started.borrow_mut().push(id);
                    if id == 0 {
                        Gate {
                            released: first_released,
                            waker: first_waker,
                        }
                        .await;
                    }
                    finished.borrow_mut().push(id);
                }
            })
        });

        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);

        // Hold the first handler pending across multiple polls: the second handler must not start.
        assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
        assert_eq!(&*started.borrow(), &[0]);
        assert!(finished.borrow().is_empty());

        assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
        assert_eq!(&*started.borrow(), &[0]);
        assert!(finished.borrow().is_empty());

        // Release the first handler: remaining messages start and finish strictly in order.
        first_released.set(true);
        if let Some(w) = first_waker.borrow_mut().take() {
            w.wake();
        }
        assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Ready(())));
        assert_eq!(&*started.borrow(), &[0, 1, 2]);
        assert_eq!(&*finished.borrow(), &[0, 1, 2]);
    }

    #[test]
    fn queue_batch_dispatch_bounds_concurrency_isolates_failures_and_outperforms_serial() {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
            task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
        };

        const OPT_IN_CONCURRENCY: usize = 6;

        fn noop_waker() -> Waker {
            unsafe fn clone(_: *const ()) -> RawWaker {
                RawWaker::new(std::ptr::null(), &VTABLE)
            }
            unsafe fn noop(_: *const ()) {}
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
        }

        // Cooperative tick-based driver: each outer poll advances all currently in-flight futures by one I/O tick.
        fn drive_ticks<F: Future>(
            fut: F,
            pending_wakers: &Rc<RefCell<Vec<Waker>>>,
        ) -> (F::Output, usize) {
            let waker = noop_waker();
            let mut cx = Context::from_waker(&waker);
            let mut fut = Box::pin(fut);
            for tick in 1..=256 {
                if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
                    return (out, tick);
                }
                let wakers = std::mem::take(&mut *pending_wakers.borrow_mut());
                for w in wakers {
                    w.wake();
                }
            }
            panic!("test future did not complete within 256 ticks");
        }

        struct SimIo {
            remaining_ticks: usize,
            pending_wakers: Rc<RefCell<Vec<Waker>>>,
        }
        impl Unpin for SimIo {}
        impl Future for SimIo {
            type Output = ();
            fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
                if self.remaining_ticks > 0 {
                    self.remaining_ticks -= 1;
                    self.pending_wakers.borrow_mut().push(cx.waker().clone());
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            }
        }

        let run_batch = |messages: Vec<(usize, bool, usize)>, concurrency: usize| {
            let pending_wakers = Rc::new(RefCell::new(Vec::new()));
            let in_flight = Rc::new(Cell::new(0usize));
            let peak = Rc::new(Cell::new(0usize));
            let acked = Rc::new(RefCell::new(Vec::new()));
            let retried = Rc::new(RefCell::new(Vec::new()));

            let fut = {
                let pending_wakers = pending_wakers.clone();
                let in_flight = in_flight.clone();
                let peak = peak.clone();
                let acked = acked.clone();
                let retried = retried.clone();
                dispatch_queue_batch(messages, concurrency, move |(id, should_fail, ticks)| {
                    let pending_wakers = pending_wakers.clone();
                    let in_flight = in_flight.clone();
                    let peak = peak.clone();
                    let acked = acked.clone();
                    let retried = retried.clone();
                    async move {
                        let current = in_flight.get() + 1;
                        in_flight.set(current);
                        if current > peak.get() {
                            peak.set(current);
                        }
                        SimIo {
                            remaining_ticks: ticks,
                            pending_wakers,
                        }
                        .await;
                        in_flight.set(in_flight.get() - 1);
                        let outcome: std::result::Result<(), Retry> = if should_fail {
                            Err(Retry::because("simulated failure"))
                        } else {
                            Ok(())
                        };
                        match outcome {
                            Ok(()) => acked.borrow_mut().push(id),
                            Err(_) => retried.borrow_mut().push(id),
                        }
                    }
                })
            };

            let ((), ticks) = drive_ticks(fut, &pending_wakers);
            assert_eq!(in_flight.get(), 0);
            let mut acked = acked.borrow().clone();
            let mut retried = retried.borrow().clone();
            acked.sort_unstable();
            retried.sort_unstable();
            (peak.get(), ticks, acked, retried)
        };

        // Empty batch completes without running any task.
        let (empty_peak, _, empty_acked, empty_retried) = run_batch(vec![], OPT_IN_CONCURRENCY);
        assert_eq!(empty_peak, 0);
        assert!(empty_acked.is_empty());
        assert!(empty_retried.is_empty());

        // Single-message batch completes cleanly with peak concurrency 1.
        let (single_peak, _, single_acked, single_retried) =
            run_batch(vec![(42, false, 2)], OPT_IN_CONCURRENCY);
        assert_eq!(single_peak, 1);
        assert_eq!(single_acked, vec![42]);
        assert!(single_retried.is_empty());

        // 12-message batch with mixed successes and failures:
        // peak concurrency stays within 2..=6 (hits 6), failures do not cancel siblings,
        // and bounded concurrent dispatch finishes strictly faster than serial execution.
        let batch: Vec<(usize, bool, usize)> = (0..12).map(|id| (id, id % 4 == 1, 3)).collect();
        let (peak, concurrent_ticks, acked, retried) = run_batch(batch.clone(), OPT_IN_CONCURRENCY);
        let (serial_peak, serial_ticks, serial_acked, serial_retried) =
            run_batch(batch, DEFAULT_QUEUE_BATCH_CONCURRENCY);

        assert!(
            (2..=OPT_IN_CONCURRENCY).contains(&peak),
            "expected peak concurrency in 2..={OPT_IN_CONCURRENCY}, got {peak}"
        );
        assert_eq!(peak, OPT_IN_CONCURRENCY);
        assert_eq!(serial_peak, 1);
        assert_eq!(acked, vec![0, 2, 3, 4, 6, 7, 8, 10, 11]);
        assert_eq!(retried, vec![1, 5, 9]);
        assert_eq!(acked, serial_acked);
        assert_eq!(retried, serial_retried);
        assert!(
            concurrent_ticks < serial_ticks,
            "expected bounded concurrent batch ({concurrent_ticks} ticks) to finish faster than serial ({serial_ticks} ticks)"
        );
    }

    #[test]
    fn a_retired_session_is_deleted_while_the_record_is_told() {
        use std::{
            cell::Cell,
            task::{Context, Poll, Waker},
        };
        // Whichever of the two is slow, the other finishes in the meantime, and what the record answered (an error
        // here) is returned only when both are done
        for slow_delete in [true, false] {
            let (deleted, told, open) = (Cell::new(false), Cell::new(false), Cell::new(false));
            let step = |slow: bool, done| {
                let open = &open;
                async move {
                    std::future::poll_fn(|_| {
                        if slow && !open.get() {
                            Poll::Pending
                        } else {
                            Poll::Ready(())
                        }
                    })
                    .await;
                    Cell::set(done, true);
                }
            };
            let mut both = std::pin::pin!(delete_and_tell(step(slow_delete, &deleted), async {
                step(!slow_delete, &told).await;
                Err::<(), _>("the record did not answer")
            }));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(
                both.as_mut().poll(&mut cx).is_pending(),
                "slow_delete: {slow_delete}"
            );
            assert_eq!((deleted.get(), told.get()), (!slow_delete, slow_delete));
            open.set(true);
            assert_eq!(
                both.as_mut().poll(&mut cx),
                Poll::Ready(Err("the record did not answer"))
            );
            assert!(deleted.get() && told.get());
        }
    }

    #[test]
    fn overlap_stream_polls_deferred_session_and_multi_await_islands_before_html_eof() {
        use futures_util::Stream;
        use std::{
            cell::{Cell, RefCell},
            collections::VecDeque,
            rc::Rc,
            task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
        };

        fn noop_waker() -> Waker {
            unsafe fn clone(_: *const ()) -> RawWaker {
                RawWaker::new(std::ptr::null(), &VTABLE)
            }
            unsafe fn noop(_: *const ()) {}
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
        }

        struct YieldThen<T> {
            remaining_pending: usize,
            value: Option<T>,
        }
        impl<T> Unpin for YieldThen<T> {}
        impl<T> Future for YieldThen<T> {
            type Output = T;
            fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
                if self.remaining_pending > 0 {
                    self.remaining_pending -= 1;
                    cx.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(self.value.take().expect("YieldThen polled after Ready"))
                }
            }
        }

        struct SlowChunks {
            chunks: VecDeque<(usize, Result<Vec<u8>>)>,
            eof: Rc<Cell<bool>>,
        }
        impl Unpin for SlowChunks {}
        impl Stream for SlowChunks {
            type Item = Result<Vec<u8>>;

            fn poll_next(
                mut self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Option<Self::Item>> {
                if let Some((pending, _)) = self.chunks.front_mut() {
                    if *pending > 0 {
                        *pending -= 1;
                        return Poll::Pending;
                    }
                    let (_, chunk) = self.chunks.pop_front().unwrap();
                    Poll::Ready(Some(chunk))
                } else {
                    self.eof.set(true);
                    Poll::Ready(None)
                }
            }
        }

        fn drive_stream<S>(stream: S) -> (Vec<String>, usize)
        where
            S: Stream<Item = Result<Vec<u8>>>,
        {
            let waker = noop_waker();
            let mut cx = Context::from_waker(&waker);
            let mut stream = Box::pin(stream);
            let mut out = Vec::new();
            let mut polls = 0usize;
            for _ in 0..128 {
                polls += 1;
                match stream.as_mut().poll_next(&mut cx) {
                    Poll::Ready(Some(Ok(bytes))) => out.push(String::from_utf8(bytes).unwrap()),
                    Poll::Ready(Some(Err(e))) => panic!("unexpected stream error: {e}"),
                    Poll::Ready(None) => return (out, polls),
                    Poll::Pending => {}
                }
            }
            panic!("test stream did not finish within 128 polls");
        }

        fn drive_future<F: Future>(fut: F) -> F::Output {
            let waker = noop_waker();
            let mut cx = Context::from_waker(&waker);
            let mut fut = Box::pin(fut);
            for _ in 0..32 {
                if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
                    return out;
                }
            }
            panic!("test future did not complete within 32 polls");
        }

        // 1. ForIslands path: Shared Renderer wins the race (SessionTiming::Pending) and streams 3 slow HTML chunks
        //    while deferred session lookup + multi-await island execute in overlapped.patches.
        let build_for_islands = || {
            let html_eof = Rc::new(Cell::new(false));
            let events = Rc::new(RefCell::new(Vec::<(&'static str, bool)>::new()));
            let events_for_session = events.clone();
            let html_eof_for_session = html_eof.clone();
            let events_for_island = events.clone();
            let html_eof_for_island = html_eof.clone();

            let session_fut: Boxed<Result<Option<Session>>> = Box::pin(async move {
                YieldThen {
                    remaining_pending: 1,
                    value: Some(()),
                }
                .await;
                events_for_session
                    .borrow_mut()
                    .push(("session_done", html_eof_for_session.get()));
                Ok(None)
            });

            let overlapped = drive_future(overlap_shared_renderer_and_session(
                async { Ok::<u16, Error>(200) },
                session_fut,
                |status: &u16| *status,
                move |_session| {
                    let fragments: FuturesUnordered<Boxed<Result<Vec<u8>>>> =
                        FuturesUnordered::new();
                    let events_a = events_for_island.clone();
                    let eof_a = html_eof_for_island.clone();
                    fragments.push(Box::pin(async move {
                        YieldThen {
                            remaining_pending: 1,
                            value: Some(()),
                        }
                        .await;
                        YieldThen {
                            remaining_pending: 1,
                            value: Some(()),
                        }
                        .await;
                        events_a.borrow_mut().push(("island_ready", eof_a.get()));
                        Ok(b"<hermet-patch for=\"recent\">ok</hermet-patch>\n".to_vec())
                    }));
                    fragments
                },
                |_e, _elapsed| panic!("unexpected session error"),
                || 100,
                100,
                100,
                100,
            ))
            .unwrap();
            assert_eq!(overlapped.session_timing, SessionTiming::Pending);

            let html = SlowChunks {
                chunks: VecDeque::from([
                    (1, Ok(b"<!doctype html><html>".to_vec())),
                    (1, Ok(b"<body>chunk1".to_vec())),
                    (1, Ok(b"chunk2".to_vec())),
                ]),
                eof: html_eof,
            };
            let tail = stream::once(async { Ok::<Vec<u8>, Error>(TAIL.as_bytes().to_vec()) });
            (html, overlapped.patches, tail, events)
        };

        let (html_ov, patches_ov, tail_ov, events_ov) = build_for_islands();
        let (chunks_ov, polls_ov) =
            drive_stream(OverlapStream::new(html_ov, patches_ov).chain(tail_ov));

        let (html_ch, patches_ch, tail_ch, events_ch) = build_for_islands();
        let (chunks_ch, polls_ch) = drive_stream(html_ch.chain(patches_ch).chain(tail_ch));

        // Exact output order preserved: all HTML chunks, then patch, then TAIL.
        let expected = vec![
            "<!doctype html><html>".to_string(),
            "<body>chunk1".to_string(),
            "chunk2".to_string(),
            "<hermet-patch for=\"recent\">ok</hermet-patch>\n".to_string(),
            TAIL.to_string(),
        ];
        assert_eq!(chunks_ov, expected);
        assert_eq!(chunks_ch, expected);

        // With OverlapStream, session and island both finished before HTML EOF; with chain, both waited until after EOF.
        assert_eq!(
            *events_ov.borrow(),
            vec![("session_done", false), ("island_ready", false)]
        );
        assert_eq!(
            *events_ch.borrow(),
            vec![("session_done", true), ("island_ready", true)]
        );
        assert!(
            polls_ov < polls_ch,
            "expected OverlapStream ({polls_ov} polls) to take fewer poll rounds than chain ({polls_ch} polls)"
        );

        // 2. BeforeSharedRenderer path: pre-header `ready` patches + multi-await FuturesUnordered with sends_something filter.
        let build_before_shared_renderer = || {
            let html_eof = Rc::new(Cell::new(false));
            let finished_before_eof = Rc::new(RefCell::new(Vec::<(&'static str, bool)>::new()));
            let ready: Vec<Result<Vec<u8>>> =
                vec![Ok(b"<hermet-patch for=\"pre\">0</hermet-patch>\n".to_vec())];
            let fragments: FuturesUnordered<Boxed<Result<Vec<u8>>>> = FuturesUnordered::new();

            // Multi-await island that finishes during HTML streaming
            let f1 = finished_before_eof.clone();
            let eof1 = html_eof.clone();
            fragments.push(Box::pin(async move {
                YieldThen {
                    remaining_pending: 1,
                    value: Some(()),
                }
                .await;
                YieldThen {
                    remaining_pending: 1,
                    value: Some(()),
                }
                .await;
                f1.borrow_mut().push(("fast", eof1.get()));
                Ok(b"<hermet-patch for=\"fast\">1</hermet-patch>\n".to_vec())
            }));
            // Island returning empty Ok(Vec::new()) must be filtered out by sends_something
            fragments.push(Box::pin(async move {
                YieldThen {
                    remaining_pending: 1,
                    value: Some(()),
                }
                .await;
                Ok(Vec::new())
            }));
            // Slow island that finishes AFTER HTML EOF (verifies post-EOF forwarding from `second`)
            let f2 = finished_before_eof.clone();
            let eof2 = html_eof.clone();
            fragments.push(Box::pin(async move {
                YieldThen {
                    remaining_pending: 6,
                    value: Some(()),
                }
                .await;
                f2.borrow_mut().push(("slow", eof2.get()));
                Ok(b"<hermet-patch for=\"slow\">2</hermet-patch>\n".to_vec())
            }));

            let html = SlowChunks {
                chunks: VecDeque::from([
                    (1, Ok(b"<html-a>".to_vec())),
                    (2, Ok(b"<html-b>".to_vec())),
                ]),
                eof: html_eof,
            };
            let patches = stream::iter(ready)
                .chain(fragments.filter(|f| std::future::ready(sends_something(f))));
            let tail = stream::once(async { Ok::<Vec<u8>, Error>(TAIL.as_bytes().to_vec()) });
            (html, patches, tail, finished_before_eof)
        };

        let (html_ov, patches_ov, tail_ov, ev_ov) = build_before_shared_renderer();
        let (chunks_ov, polls_ov) =
            drive_stream(OverlapStream::new(html_ov, patches_ov).chain(tail_ov));

        let (html_ch, patches_ch, tail_ch, _ev_ch) = build_before_shared_renderer();
        let (chunks_ch, polls_ch) = drive_stream(html_ch.chain(patches_ch).chain(tail_ch));

        let expected_before = vec![
            "<html-a>".to_string(),
            "<html-b>".to_string(),
            "<hermet-patch for=\"pre\">0</hermet-patch>\n".to_string(),
            "<hermet-patch for=\"fast\">1</hermet-patch>\n".to_string(),
            "<hermet-patch for=\"slow\">2</hermet-patch>\n".to_string(),
            TAIL.to_string(),
        ];
        assert_eq!(chunks_ov, expected_before);
        assert_eq!(chunks_ch, expected_before);
        assert_eq!(*ev_ov.borrow(), vec![("fast", false), ("slow", true)]);
        assert!(
            polls_ov < polls_ch,
            "expected OverlapStream ({polls_ov} polls) to take fewer poll rounds than chain ({polls_ch} polls)"
        );
    }

    #[test]
    fn overlap_stream_propagates_first_error_cancels_second_on_drop_and_clears_empty_second() {
        use futures_util::Stream;
        use std::{
            cell::Cell,
            collections::VecDeque,
            rc::Rc,
            task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
        };

        fn noop_waker() -> Waker {
            unsafe fn clone(_: *const ()) -> RawWaker {
                RawWaker::new(std::ptr::null(), &VTABLE)
            }
            unsafe fn noop(_: *const ()) {}
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
        }

        struct DropFlag(Rc<Cell<bool>>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }

        // 1. Error from `first` propagates immediately, and dropping the stream drops in-flight `second` futures.
        let dropped = Rc::new(Cell::new(false));
        let flag = DropFlag(dropped.clone());
        let pending_second = stream::once(async move {
            let _guard = flag;
            std::future::pending::<Result<Vec<u8>>>().await
        });
        let failing_first = stream::iter(vec![
            Ok::<Vec<u8>, Error>(b"<p>part1</p>".to_vec()),
            Err(Error::RustError("shared_renderer body failed".into())),
        ]);
        let mut overlapped = OverlapStream::new(failing_first, pending_second);
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);

        let first_item = Pin::new(&mut overlapped).poll_next(&mut cx);
        assert!(matches!(first_item, Poll::Ready(Some(Ok(ref b))) if b == b"<p>part1</p>"));
        assert!(!dropped.get());

        let err_item = Pin::new(&mut overlapped).poll_next(&mut cx);
        assert!(
            matches!(err_item, Poll::Ready(Some(Err(ref e))) if e.to_string().contains("shared_renderer body failed"))
        );

        drop(overlapped);
        assert!(
            dropped.get(),
            "dropping OverlapStream must drop in-flight second futures"
        );

        // 2. Empty `second` (non-200 or PageSessionNeed::None) is untouched before the first ready HTML chunk
        //    and clears on the subsequent poll with zero buffered patches.
        let html = stream::iter(VecDeque::from([
            Ok::<Vec<u8>, Error>(b"<html>".to_vec()),
            Ok::<Vec<u8>, Error>(b"</html>".to_vec()),
        ]));
        let mut empty_overlap = OverlapStream::new(html, stream::empty::<Result<Vec<u8>>>());
        let first_chunk = Pin::new(&mut empty_overlap).poll_next(&mut cx);
        assert!(matches!(first_chunk, Poll::Ready(Some(Ok(ref b))) if b == b"<html>"));
        assert!(
            empty_overlap.second.is_some(),
            "second stream must not be polled before an immediately ready first chunk"
        );
        assert!(
            empty_overlap.buffered.is_empty(),
            "empty second stream must buffer zero items"
        );

        let second_chunk = Pin::new(&mut empty_overlap).poll_next(&mut cx);
        assert!(matches!(second_chunk, Poll::Ready(Some(Ok(ref b))) if b == b"</html>"));
        assert!(
            empty_overlap.second.is_none(),
            "empty second stream must clear once polled"
        );
        assert!(
            empty_overlap.buffered.is_empty(),
            "empty second stream must buffer zero items"
        );
        let done = Pin::new(&mut empty_overlap).poll_next(&mut cx);
        assert!(matches!(done, Poll::Ready(None)));
    }

    #[test]
    fn overlap_stream_returns_immediately_ready_first_html_chunk_before_polling_patches() {
        use futures_util::Stream;
        use std::{
            cell::Cell,
            collections::VecDeque,
            rc::Rc,
            task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
        };

        fn noop_waker() -> Waker {
            unsafe fn clone(_: *const ()) -> RawWaker {
                RawWaker::new(std::ptr::null(), &VTABLE)
            }
            unsafe fn noop(_: *const ()) {}
            static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
            unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
        }

        struct CountingStream<S> {
            inner: S,
            polls: Rc<Cell<usize>>,
            yielded: Rc<Cell<usize>>,
        }
        impl<S: Unpin> Unpin for CountingStream<S> {}
        impl<S: Stream + Unpin> Stream for CountingStream<S> {
            type Item = S::Item;

            fn poll_next(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<Option<Self::Item>> {
                self.polls.set(self.polls.get() + 1);
                let out = Pin::new(&mut self.inner).poll_next(cx);
                if matches!(out, Poll::Ready(Some(_))) {
                    self.yielded.set(self.yielded.get() + 1);
                }
                out
            }
        }

        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);

        // 1. Immediately ready first HTML chunk + 32 ready patches: first poll must return the HTML chunk
        //    without polling or buffering any patches; subsequent polls drive and buffer patches in FIFO order.
        let patch_polls = Rc::new(Cell::new(0usize));
        let patch_yielded = Rc::new(Cell::new(0usize));
        let patches: VecDeque<Result<Vec<u8>>> = (0..32)
            .map(|i| Ok(format!("<hermet-patch for=\"p{i}\">{i}</hermet-patch>\n").into_bytes()))
            .collect();
        let counting_patches = CountingStream {
            inner: stream::iter(patches),
            polls: patch_polls.clone(),
            yielded: patch_yielded.clone(),
        };
        let html = stream::iter(VecDeque::from([
            Ok::<Vec<u8>, Error>(b"<!doctype html><html><head></head>".to_vec()),
            Ok::<Vec<u8>, Error>(b"<body>body".to_vec()),
        ]));

        let mut overlapped = OverlapStream::new(html, counting_patches);

        // First poll returns the immediately ready HTML chunk without touching the patch stream.
        let first = Pin::new(&mut overlapped).poll_next(&mut cx);
        assert!(
            matches!(first, Poll::Ready(Some(Ok(ref b))) if b == b"<!doctype html><html><head></head>")
        );
        assert_eq!(
            patch_polls.get(),
            0,
            "patch stream must not be polled before the first ready HTML chunk"
        );
        assert_eq!(
            patch_yielded.get(),
            0,
            "no patches may be consumed before the first ready HTML chunk"
        );
        assert!(overlapped.buffered.is_empty());

        // Second poll drives patches while emitting the next HTML chunk.
        let second = Pin::new(&mut overlapped).poll_next(&mut cx);
        assert!(matches!(second, Poll::Ready(Some(Ok(ref b))) if b == b"<body>body"));
        assert_eq!(
            patch_yielded.get(),
            32,
            "subsequent polls should drive ready patches while HTML streams"
        );
        assert_eq!(overlapped.buffered.len(), 32);

        // Remaining polls emit all 32 patches in exact FIFO order and then terminate.
        for i in 0..32 {
            let expected = format!("<hermet-patch for=\"p{i}\">{i}</hermet-patch>\n");
            let item = Pin::new(&mut overlapped).poll_next(&mut cx);
            assert!(
                matches!(item, Poll::Ready(Some(Ok(ref b))) if b == expected.as_bytes()),
                "expected patch {i} in FIFO order"
            );
        }
        assert!(matches!(
            Pin::new(&mut overlapped).poll_next(&mut cx),
            Poll::Ready(None)
        ));

        // 2. Empty `first` stream falls through immediately to `second` without an extra Pending poll.
        let mut empty_first = OverlapStream::new(
            stream::empty::<Result<Vec<u8>>>(),
            stream::iter(vec![Ok::<Vec<u8>, Error>(
                b"<hermet-patch for=\"only\">1</hermet-patch>\n".to_vec(),
            )]),
        );
        let item = Pin::new(&mut empty_first).poll_next(&mut cx);
        assert!(
            matches!(item, Poll::Ready(Some(Ok(ref b))) if b == b"<hermet-patch for=\"only\">1</hermet-patch>\n")
        );
        assert!(matches!(
            Pin::new(&mut empty_first).poll_next(&mut cx),
            Poll::Ready(None)
        ));
    }

    #[test]
    fn extract_session_kv_values_preserves_present_empty_and_absent_markers() {
        use std::collections::HashMap;

        let s_key = crate::session_key("sid1");
        let e_key = crate::ended_key("sid1");
        let r_key = crate::revoked_key("utag1");

        // All three keys present with non-empty values.
        let map = HashMap::from([
            (s_key.clone(), Some("{\"user\":\"u1\"}".to_string())),
            (e_key.clone(), Some("1".to_string())),
            (r_key.clone(), Some("1700000000000".to_string())),
        ]);
        let SessionKvValues {
            text,
            ended,
            revoked,
        } = extract_session_kv_values(map, &s_key, &e_key, &r_key).expect("all keys present");
        assert_eq!(text.as_deref(), Some("{\"user\":\"u1\"}"));
        assert_eq!(ended.as_deref(), Some("1"));
        assert_eq!(revoked.as_deref(), Some("1700000000000"));

        // Empty string values must stay Some("") so ended rejects, revoked fails closed, and session marks cookie.stored.
        let empty_map = HashMap::from([
            (s_key.clone(), Some(String::new())),
            (e_key.clone(), Some(String::new())),
            (r_key.clone(), Some(String::new())),
        ]);
        let SessionKvValues {
            text,
            ended,
            revoked,
        } = extract_session_kv_values(empty_map, &s_key, &e_key, &r_key)
            .expect("empty strings preserved");
        assert_eq!(text.as_deref(), Some(""));
        assert_eq!(ended.as_deref(), Some(""));
        assert_eq!(revoked.as_deref(), Some(""));

        // Absent KV keys (explicit null / Some(None) in map) return None rather than erroring.
        let absent_map = HashMap::from([
            (s_key.clone(), None),
            (e_key.clone(), None),
            (r_key.clone(), None),
        ]);
        let SessionKvValues {
            text,
            ended,
            revoked,
        } = extract_session_kv_values(absent_map, &s_key, &e_key, &r_key)
            .expect("explicit null markers allowed");
        assert_eq!(text, None);
        assert_eq!(ended, None);
        assert_eq!(revoked, None);
    }

    #[test]
    fn extract_session_kv_values_fails_closed_when_any_key_is_omitted() {
        use std::collections::HashMap;

        let sample_id = "sid2";
        let sample_tag = "utag2";
        let s_key = crate::session_key(sample_id);
        let e_key = crate::ended_key(sample_id);
        let r_key = crate::revoked_key(sample_tag);

        // Missing session key.
        let missing_session = HashMap::from([(e_key.clone(), None), (r_key.clone(), None)]);
        let err = extract_session_kv_values(missing_session, &s_key, &e_key, &r_key).unwrap_err();
        assert!(
            err.contains("session"),
            "expected error to mention session kind, got: {err}"
        );
        assert!(
            !err.contains(sample_id),
            "error must not leak session id, got: {err}"
        );
        assert!(
            !err.contains(sample_tag),
            "error must not leak user tag, got: {err}"
        );

        // Missing ended key must error rather than treating logout marker as absent.
        let missing_ended = HashMap::from([
            (s_key.clone(), Some("{\"user\":\"u2\"}".to_string())),
            (r_key.clone(), None),
        ]);
        let err = extract_session_kv_values(missing_ended, &s_key, &e_key, &r_key).unwrap_err();
        assert!(
            err.contains("ended"),
            "expected error to mention ended kind, got: {err}"
        );
        assert!(
            !err.contains(sample_id),
            "error must not leak session id, got: {err}"
        );
        assert!(
            !err.contains(sample_tag),
            "error must not leak user tag, got: {err}"
        );

        // Missing revoked key must error rather than treating revocation marker as absent.
        let missing_revoked = HashMap::from([
            (s_key.clone(), Some("{\"user\":\"u2\"}".to_string())),
            (e_key.clone(), None),
        ]);
        let err = extract_session_kv_values(missing_revoked, &s_key, &e_key, &r_key).unwrap_err();
        assert!(
            err.contains("revoked"),
            "expected error to mention revoked kind, got: {err}"
        );
        assert!(
            !err.contains(sample_id),
            "error must not leak session id, got: {err}"
        );
        assert!(
            !err.contains(sample_tag),
            "error must not leak user tag, got: {err}"
        );

        // Empty bulk response map.
        let empty = HashMap::new();
        let err = extract_session_kv_values(empty, &s_key, &e_key, &r_key).unwrap_err();
        assert!(
            err.contains("session"),
            "expected error to mention session kind, got: {err}"
        );
        assert!(
            !err.contains(sample_id),
            "error must not leak session id, got: {err}"
        );
        assert!(
            !err.contains(sample_tag),
            "error must not leak user tag, got: {err}"
        );
    }

    #[test]
    fn incoming_is_send_and_sync_with_first_access_on_different_thread() {
        fn check<T: Send + Sync>() {}
        check::<crate::Incoming>();

        // Create Incoming on the main thread via the transferable snapshot storage path
        // (the same HeaderStorage used by Incoming::from on multi-threaded targets) and
        // perform the very first header/cookie/ip lookups on a different thread.
        let incoming = Incoming::from_snapshot(
            "GET",
            "/health",
            None,
            vec![
                ("x-check".to_string(), "ok".to_string()),
                (
                    "cookie".to_string(),
                    "session=abc123; theme=dark".to_string(),
                ),
                ("cf-connecting-ip".to_string(), "203.0.113.10".to_string()),
            ],
            Some("JP".to_string()),
        );
        let moved = incoming.clone();
        let handle = std::thread::spawn(move || {
            (
                moved.header("x-check").map(str::to_string),
                moved.cookie("session").map(str::to_string),
                moved.ip().map(str::to_string),
            )
        });
        let (hdr, cookie, ip) = handle.join().unwrap();
        assert_eq!(hdr.as_deref(), Some("ok"));
        assert_eq!(cookie.as_deref(), Some("abc123"));
        assert_eq!(ip.as_deref(), Some("203.0.113.10"));
        assert_eq!(incoming.header("X-Check"), Some("ok"));

        // Dropping the creator's handle before another thread performs the first lookup
        // must also retain all headers.
        let dropped_on_creator = Incoming::from_snapshot(
            "POST",
            "/checkout",
            None,
            vec![("sec-fetch-mode".to_string(), "navigate".to_string())],
            None,
        );
        let moved_only = dropped_on_creator.clone();
        drop(dropped_on_creator);
        let handle =
            std::thread::spawn(move || moved_only.header("SEC-FETCH-MODE").map(str::to_string));
        assert_eq!(handle.join().unwrap().as_deref(), Some("navigate"));
    }

    #[test]
    fn incoming_clone_shares_arc_allocation() {
        let incoming = Incoming::from_snapshot(
            "GET",
            "/products/42",
            Some("sort=price".to_string()),
            Vec::new(),
            Some("JP".to_string()),
        );
        let cloned_a = incoming.clone();
        let cloned_b = cloned_a.clone();

        assert!(std::sync::Arc::ptr_eq(&incoming.inner, &cloned_a.inner));
        assert!(std::sync::Arc::ptr_eq(&incoming.inner, &cloned_b.inner));
        assert_eq!(incoming.path().as_ptr(), cloned_a.path().as_ptr());
        assert_eq!(incoming.path().as_ptr(), cloned_b.path().as_ptr());
        assert_eq!(incoming.method().as_ptr(), cloned_a.method().as_ptr());
        assert_eq!(incoming.query(), Some("sort=price"));
        assert_eq!(incoming.country(), Some("JP"));
    }

    #[test]
    fn incoming_header_lookup_is_case_insensitive() {
        let incoming = Incoming::from_snapshot(
            "POST",
            "/checkout",
            None,
            vec![
                ("Sec-Fetch-Mode".to_string(), "navigate".to_string()),
                ("x-custom-token".to_string(), "tok-99".to_string()),
                ("CF-Connecting-IP".to_string(), "198.51.100.7".to_string()),
                ("Cookie".to_string(), "sid=xyz".to_string()),
            ],
            None,
        );

        assert_eq!(incoming.header("sec-fetch-mode"), Some("navigate"));
        assert_eq!(incoming.header("SEC-FETCH-MODE"), Some("navigate"));
        assert_eq!(incoming.header("X-Custom-Token"), Some("tok-99"));
        assert_eq!(incoming.header("X-CUSTOM-TOKEN"), Some("tok-99"));
        assert_eq!(incoming.ip(), Some("198.51.100.7"));
        assert_eq!(incoming.cookie("sid"), Some("xyz"));
        assert_eq!(incoming.header("missing"), None);
    }

    #[test]
    fn incoming_middleware_microbenchmark() {
        // Repeatable native microbenchmark matching examples/shop/src/middleware.rs
        // (20 request headers, 3 before hooks + 1 after hook).
        // Defaults to 1,000 iterations for fast `cargo test` runs; set
        // `HERMET_INCOMING_BENCH_ITERS=100000` with `--release -- --nocapture`
        // for full measurements.
        // Compares the prior eager + deep-clone Incoming behavior against the
        // gated / Arc-shared transferable Incoming on native targets for:
        //   1. no middleware (fast-path skipping Incoming construction),
        //   2. path-only middleware (4 hooks reading path/method),
        //   3. header-reading middleware (4 hooks reading header/cookie/ip).
        let iterations: usize = std::env::var("HERMET_INCOMING_BENCH_ITERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1_000);
        const HOOKS: usize = 4;

        #[derive(Clone)]
        struct EagerIncoming {
            method: String,
            path: String,
            _query: Option<String>,
            headers: Vec<(String, String)>,
            _country: Option<String>,
        }

        impl EagerIncoming {
            fn header(&self, name: &str) -> Option<&str> {
                let name = name.to_ascii_lowercase();
                self.headers
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.as_str())
            }
        }

        let sample_headers: Vec<(String, String)> = (0..17)
            .map(|i| {
                (
                    format!("x-header-{i:02}"),
                    format!("value-payload-{i:02}-abcdefghij"),
                )
            })
            .chain([
                ("sec-fetch-mode".to_string(), "navigate".to_string()),
                (
                    "cookie".to_string(),
                    "session=abc123; locale=en".to_string(),
                ),
                ("cf-connecting-ip".to_string(), "203.0.113.42".to_string()),
            ])
            .collect();
        assert_eq!(sample_headers.len(), 20);

        // 1. No middleware
        let t_eager_none = std::time::Instant::now();
        for _ in 0..iterations {
            let inc = EagerIncoming {
                method: "GET".to_string(),
                path: "/products".to_string(),
                _query: None,
                headers: sample_headers.clone(),
                _country: Some("JP".to_string()),
            };
            std::hint::black_box(&inc);
        }
        let d_eager_none = t_eager_none.elapsed();

        let t_gated_none = std::time::Instant::now();
        for _ in 0..iterations {
            let empty_before = std::hint::black_box(true);
            let empty_after = std::hint::black_box(true);
            if !(empty_before && empty_after) {
                let _ = Incoming::from_snapshot(
                    "GET",
                    "/products",
                    None,
                    sample_headers.clone(),
                    Some("JP".to_string()),
                );
            }
        }
        let d_gated_none = t_gated_none.elapsed();

        // 2. Path-only middleware (4 hooks matching examples/shop/src/middleware.rs)
        let t_eager_path = std::time::Instant::now();
        for _ in 0..iterations {
            let inc = EagerIncoming {
                method: "GET".to_string(),
                path: "/products".to_string(),
                _query: None,
                headers: sample_headers.clone(),
                _country: Some("JP".to_string()),
            };
            for _ in 0..HOOKS {
                let c = inc.clone();
                std::hint::black_box((c.path.as_str(), c.method.as_str()));
            }
        }
        let d_eager_path = t_eager_path.elapsed();

        let t_shared_path = std::time::Instant::now();
        for _ in 0..iterations {
            let inc = Incoming::from_snapshot(
                "GET",
                "/products",
                None,
                sample_headers.clone(),
                Some("JP".to_string()),
            );
            for _ in 0..HOOKS {
                let c = inc.clone();
                std::hint::black_box((c.path(), c.method()));
            }
        }
        let d_shared_path = t_shared_path.elapsed();

        // 3. Header-reading middleware (4 hooks reading header/cookie/ip)
        let t_eager_hdr = std::time::Instant::now();
        for _ in 0..iterations {
            let inc = EagerIncoming {
                method: "GET".to_string(),
                path: "/products".to_string(),
                _query: None,
                headers: sample_headers.clone(),
                _country: Some("JP".to_string()),
            };
            for _ in 0..HOOKS {
                let c = inc.clone();
                std::hint::black_box((
                    c.header("sec-fetch-mode"),
                    c.header("cf-connecting-ip"),
                    c.header("cookie"),
                ));
            }
        }
        let d_eager_hdr = t_eager_hdr.elapsed();

        let t_shared_hdr = std::time::Instant::now();
        for _ in 0..iterations {
            let inc = Incoming::from_snapshot(
                "GET",
                "/products",
                None,
                sample_headers.clone(),
                Some("JP".to_string()),
            );
            for _ in 0..HOOKS {
                let c = inc.clone();
                std::hint::black_box((c.header("sec-fetch-mode"), c.ip(), c.cookie("session")));
            }
        }
        let d_shared_hdr = t_shared_hdr.elapsed();

        eprintln!(
            "incoming_middleware_microbenchmark ({iterations} iters, 20 headers, {HOOKS} hooks, native snapshot path):\n\
             - no middleware:     before={d_eager_none:?}, after={d_gated_none:?}\n\
             - path-only hooks:   before={d_eager_path:?}, after={d_shared_path:?}\n\
             - header-read hooks: before={d_eager_hdr:?}, after={d_shared_hdr:?}"
        );
    }

    #[test]
    fn shared_renderer_message_emits_viewport_and_main_landmark_for_gate_streaming() {
        for message in [
            "Forbidden",
            "Not found",
            "Method Not Allowed",
            "Payload Too Large",
            "Something went wrong",
        ] {
            let html = shared_renderer_message(message);
            assert_eq!(
                html,
                format!(
                    "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{message}</title></head><body><main><h1>{message}</h1></main>\n"
                )
            );
            assert!(
                !html.contains("maximum-scale=1") && !html.contains("user-scalable=no"),
                "{html}"
            );
            // Gate appends prerender::TAIL (`</body></html>\n`) after streaming the response.
            assert!(
                !html.contains("</body>") && !html.contains("</html>"),
                "{html}"
            );
            let full = format!("{html}{}", crate::prerender::TAIL);
            assert!(full.ends_with("</main>\n</body></html>\n"), "{full}");
        }
    }

    #[test]
    fn plan_exact_passes_many_batches_keys_with_single_trailing_sweep() {
        let db = crate::D1::binding("DB");
        let now = 1_700_000_123u64;
        let window = crate::ExactWindow::at(now, crate::Per::Hour);

        // Empty keys short-circuit immediately without touching D1.
        let exact = crate::Limit::exact(db, crate::LOGIN_WRONG_PER_HOUR, crate::Per::Hour);
        assert_eq!(
            plan_exact_passes_many(now, exact, crate::limit::Source::Login, &[], true),
            ExactLimitPlan::Immediate(Vec::new())
        );
        assert_eq!(
            plan_exact_passes_many(now, exact, crate::limit::Source::Login, &[], false),
            ExactLimitPlan::Immediate(Vec::new())
        );

        // Zero limit short-circuits immediately with seconds_left per key.
        let zero = crate::Limit::exact(db, 0, crate::Per::Hour);
        assert_eq!(
            plan_exact_passes_many(now, zero, crate::limit::Source::Login, &["a", "b"], true),
            ExactLimitPlan::Immediate(vec![Some(window.seconds_left), Some(window.seconds_left)])
        );

        // Single key with include_sweep=true: 1 Take + 1 Sweep.
        let single_plan =
            plan_exact_passes_many(now, exact, crate::limit::Source::Login, &["only-key"], true);
        assert_eq!(
            single_plan,
            ExactLimitPlan::Batch {
                seconds_left: window.seconds_left,
                statements: vec![
                    ExactLimitStatement::Take {
                        period: window.period,
                        window: window.window,
                        key_hash: crate::limit::Source::Login.hash("only-key"),
                        limit: crate::LOGIN_WRONG_PER_HOUR,
                    },
                    ExactLimitStatement::Sweep {
                        period: window.period,
                        oldest_kept: window.oldest_kept()
                    },
                ],
            }
        );

        // Single key with include_sweep=false: 1 Take and no Sweep.
        let single_no_sweep = plan_exact_passes_many(
            now,
            exact,
            crate::limit::Source::Login,
            &["only-key"],
            false,
        );
        assert_eq!(
            single_no_sweep,
            ExactLimitPlan::Batch {
                seconds_left: window.seconds_left,
                statements: vec![ExactLimitStatement::Take {
                    period: window.period,
                    window: window.window,
                    key_hash: crate::limit::Source::Login.hash("only-key"),
                    limit: crate::LOGIN_WRONG_PER_HOUR,
                }],
            }
        );

        // Initial window zero (oldest_kept == 0): skips no-op `window < 0` sweep even when include_sweep=true.
        let epoch_zero_window = crate::ExactWindow::at(123, crate::Per::Hour);
        assert_eq!(epoch_zero_window.oldest_kept(), 0);
        assert_eq!(
            plan_exact_passes_many(123, exact, crate::limit::Source::Login, &["only-key"], true),
            ExactLimitPlan::Batch {
                seconds_left: epoch_zero_window.seconds_left,
                statements: vec![ExactLimitStatement::Take {
                    period: epoch_zero_window.period,
                    window: epoch_zero_window.window,
                    key_hash: crate::limit::Source::Login.hash("only-key"),
                    limit: crate::LOGIN_WRONG_PER_HOUR,
                }],
            }
        );

        // Wrong login code keys (address + client IP): 1 batch with 2 ordered Takes + 1 trailing Sweep (3 statements)
        // when sweeping, or 2 Takes (2 statements) when already swept in this window.
        let addr_key = "hermet login wrong code for ada@example.com";
        let client_key = "hermet login wrong code from 203.0.113.10";
        let batched_plan = plan_exact_passes_many(
            now,
            exact,
            crate::limit::Source::Login,
            &[addr_key, client_key],
            true,
        );
        let ExactLimitPlan::Batch {
            seconds_left,
            statements,
        } = batched_plan
        else {
            panic!("expected batched D1 plan");
        };
        assert_eq!(seconds_left, window.seconds_left);
        assert_eq!(
            statements,
            vec![
                ExactLimitStatement::Take {
                    period: window.period,
                    window: window.window,
                    key_hash: crate::limit::Source::Login.hash(addr_key),
                    limit: crate::LOGIN_WRONG_PER_HOUR,
                },
                ExactLimitStatement::Take {
                    period: window.period,
                    window: window.window,
                    key_hash: crate::limit::Source::Login.hash(client_key),
                    limit: crate::LOGIN_WRONG_PER_HOUR,
                },
                ExactLimitStatement::Sweep {
                    period: window.period,
                    oldest_kept: window.oldest_kept()
                },
            ]
        );
        let batched_no_sweep = plan_exact_passes_many(
            now,
            exact,
            crate::limit::Source::Login,
            &[addr_key, client_key],
            false,
        );
        let ExactLimitPlan::Batch {
            statements: no_sweep_stmts,
            ..
        } = batched_no_sweep
        else {
            panic!("expected batched D1 plan");
        };
        assert_eq!(no_sweep_stmts.len(), 2);
        assert!(no_sweep_stmts
            .iter()
            .all(|s| matches!(s, ExactLimitStatement::Take { .. })));
    }

    #[test]
    fn exact_limit_sweep_tracker_gates_sweeps_to_once_per_window_rollover() {
        let mut tracker = ExactLimitSweepTracker::new();
        let db = crate::D1::binding("DB");
        let other_db = crate::D1::binding("OTHER_DB");
        let exact = crate::Limit::exact(db, crate::LOGIN_WRONG_PER_HOUR, crate::Per::Hour);
        let now = 1_700_000_123u64;
        let window = crate::ExactWindow::at(now, crate::Per::Hour);
        let oldest = window.oldest_kept();

        // Initial window zero never needs a sweep.
        assert!(!tracker.needs_sweep(db.name(), window.period, 0));
        tracker.record_sweep(db.name(), window.period, 0);
        assert!(tracker.entries.is_empty());

        // First call for (db, period, oldest_kept) emits Take + Sweep.
        assert!(tracker.needs_sweep(db.name(), window.period, oldest));
        let first_plan = plan_exact_passes_many(
            now,
            exact,
            crate::limit::Source::Login,
            &["k1"],
            tracker.needs_sweep(db.name(), window.period, oldest),
        );
        let ExactLimitPlan::Batch { statements, .. } = first_plan else {
            panic!("expected batch");
        };
        assert_eq!(statements.len(), 2);
        assert!(
            matches!(statements[1], ExactLimitStatement::Sweep { period, oldest_kept } if period == window.period && oldest_kept == oldest)
        );

        // A failed D1 batch does not call record_sweep, so the next call retries the sweep.
        assert!(tracker.needs_sweep(db.name(), window.period, oldest));

        // After the batch succeeds, subsequent calls in the same window emit only Take.
        tracker.record_sweep(db.name(), window.period, oldest);
        assert!(!tracker.needs_sweep(db.name(), window.period, oldest));
        let second_plan = plan_exact_passes_many(
            now + 10,
            exact,
            crate::limit::Source::Login,
            &["k2"],
            tracker.needs_sweep(db.name(), window.period, oldest),
        );
        let ExactLimitPlan::Batch { statements, .. } = second_plan else {
            panic!("expected batch");
        };
        assert_eq!(statements.len(), 1);
        assert!(matches!(statements[0], ExactLimitStatement::Take { .. }));

        // Different DB or period is tracked independently.
        assert!(tracker.needs_sweep(other_db.name(), window.period, oldest));
        assert!(tracker.needs_sweep(db.name(), crate::Per::Minute.seconds(), oldest));

        // Window rollover (oldest_kept + 1) triggers a sweep again.
        let next_now = now + window.period;
        let next_window = crate::ExactWindow::at(next_now, crate::Per::Hour);
        assert_eq!(next_window.oldest_kept(), oldest + 1);
        assert!(tracker.needs_sweep(db.name(), next_window.period, next_window.oldest_kept()));
        tracker.record_sweep(db.name(), next_window.period, next_window.oldest_kept());
        assert!(!tracker.needs_sweep(db.name(), next_window.period, next_window.oldest_kept()));

        // Out-of-order completion with an older window never regresses last_swept.
        tracker.record_sweep(db.name(), window.period, oldest);
        assert!(!tracker.needs_sweep(db.name(), next_window.period, next_window.oldest_kept()));

        // Distinct dynamic periods are capped at EXACT_LIMIT_SWEEP_TRACKER_CAP.
        let mut capped = ExactLimitSweepTracker::new();
        for period in 1..=(EXACT_LIMIT_SWEEP_TRACKER_CAP as u64 + 16) {
            capped.record_sweep(db.name(), period, 10);
        }
        assert_eq!(capped.entries.len(), EXACT_LIMIT_SWEEP_TRACKER_CAP);
        // Oldest evicted entry needs a sweep again; most recent entry is retained.
        assert!(capped.needs_sweep(db.name(), 1, 10));
        assert!(!capped.needs_sweep(db.name(), EXACT_LIMIT_SWEEP_TRACKER_CAP as u64 + 16, 10));
    }

    #[test]
    fn plan_exact_passes_many_window_statement_counts_with_sweep_gating() {
        let db = crate::D1::binding("DB");
        let exact = crate::Limit::exact(db, crate::LOGIN_WRONG_PER_HOUR, crate::Per::Hour);
        let now = 1_700_000_123u64;
        let window = crate::ExactWindow::at(now, crate::Per::Hour);

        // 100 single-key calls in one hourly window: 101 D1 statements (100 Takes + 1 Sweep) vs 200 without gating.
        let mut tracker = ExactLimitSweepTracker::new();
        let mut single_stmts = 0usize;
        let mut single_sweeps = 0usize;
        let mut ungated_single_stmts = 0usize;
        for i in 0..100u64 {
            let key = format!("k-{i}");
            let include_sweep = tracker.needs_sweep(db.name(), window.period, window.oldest_kept());
            if let ExactLimitPlan::Batch { statements, .. } = plan_exact_passes_many(
                now,
                exact,
                crate::limit::Source::Login,
                &[key.as_str()],
                include_sweep,
            ) {
                single_stmts += statements.len();
                single_sweeps += statements
                    .iter()
                    .filter(|s| matches!(s, ExactLimitStatement::Sweep { .. }))
                    .count();
                if include_sweep {
                    tracker.record_sweep(db.name(), window.period, window.oldest_kept());
                }
            }
            if let ExactLimitPlan::Batch { statements, .. } = plan_exact_passes_many(
                now,
                exact,
                crate::limit::Source::Login,
                &[key.as_str()],
                true,
            ) {
                ungated_single_stmts += statements.len();
            }
        }
        assert_eq!(ungated_single_stmts, 200);
        assert_eq!(single_stmts, 101);
        assert_eq!(single_sweeps, 1);

        // 100 two-key login calls in one hourly window: 201 D1 statements (200 Takes + 1 Sweep) vs 300 without gating.
        let mut login_tracker = ExactLimitSweepTracker::new();
        let mut login_stmts = 0usize;
        let mut login_sweeps = 0usize;
        let mut ungated_login_stmts = 0usize;
        for i in 0..100u64 {
            let addr = format!("hermet login wrong code for user{i}@example.com");
            let ip = format!("hermet login wrong code from 203.0.113.{i}");
            let keys = [addr.as_str(), ip.as_str()];
            let include_sweep =
                login_tracker.needs_sweep(db.name(), window.period, window.oldest_kept());
            if let ExactLimitPlan::Batch { statements, .. } = plan_exact_passes_many(
                now,
                exact,
                crate::limit::Source::Login,
                &keys,
                include_sweep,
            ) {
                login_stmts += statements.len();
                login_sweeps += statements
                    .iter()
                    .filter(|s| matches!(s, ExactLimitStatement::Sweep { .. }))
                    .count();
                if include_sweep {
                    login_tracker.record_sweep(db.name(), window.period, window.oldest_kept());
                }
            }
            if let ExactLimitPlan::Batch { statements, .. } =
                plan_exact_passes_many(now, exact, crate::limit::Source::Login, &keys, true)
            {
                ungated_login_stmts += statements.len();
            }
        }
        assert_eq!(ungated_login_stmts, 300);
        assert_eq!(login_stmts, 201);
        assert_eq!(login_sweeps, 1);
    }

    #[test]
    fn run_scheduled_maintenance_runs_login_sweeps_and_purge_queue_concurrently() {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
            task::{Context, Poll, Waker},
        };

        struct SimIo {
            remaining_ticks: usize,
            pending_wakers: Rc<RefCell<Vec<Waker>>>,
        }
        impl Future for SimIo {
            type Output = ();
            fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
                if self.remaining_ticks == 0 {
                    Poll::Ready(())
                } else {
                    self.remaining_ticks -= 1;
                    self.pending_wakers.borrow_mut().push(cx.waker().clone());
                    Poll::Pending
                }
            }
        }

        fn drive_ticks<F: Future>(
            fut: F,
            pending_wakers: &Rc<RefCell<Vec<Waker>>>,
        ) -> (F::Output, usize) {
            let mut fut = Box::pin(fut);
            let mut cx = Context::from_waker(Waker::noop());
            let mut ticks = 0usize;
            loop {
                match fut.as_mut().poll(&mut cx) {
                    Poll::Ready(out) => return (out, ticks),
                    Poll::Pending => {
                        let wakers: Vec<Waker> = pending_wakers.borrow_mut().drain(..).collect();
                        assert!(
                            !wakers.is_empty(),
                            "future returned Pending without registering a waker"
                        );
                        ticks += 1;
                        for w in wakers {
                            w.wake();
                        }
                    }
                }
            }
        }

        let db_a = crate::D1::binding("LOGIN_A");
        let db_b = crate::D1::binding("LOGIN_B");
        let login_dbs = [db_a, db_b];

        // 2 login DB sweeps (3 ticks, 5 ticks) + active purge queue (4 ticks):
        // sequential would take 3 + 5 + 4 = 12 ticks; concurrent takes max(3, 5, 4) = 5 ticks.
        let pending_wakers = Rc::new(RefCell::new(Vec::new()));
        let in_flight = Rc::new(Cell::new(0usize));
        let peak = Rc::new(Cell::new(0usize));
        let swept = Rc::new(RefCell::new(Vec::new()));

        let fut = {
            let pending_wakers = pending_wakers.clone();
            let in_flight = in_flight.clone();
            let peak = peak.clone();
            let swept = swept.clone();
            let pw_purge = pending_wakers.clone();
            let if_purge = in_flight.clone();
            let pk_purge = peak.clone();
            run_scheduled_maintenance(
                &login_dbs,
                move |db| {
                    let pending_wakers = pending_wakers.clone();
                    let in_flight = in_flight.clone();
                    let peak = peak.clone();
                    let swept = swept.clone();
                    let ticks = if db.name() == "LOGIN_A" { 3 } else { 5 };
                    async move {
                        let cur = in_flight.get() + 1;
                        in_flight.set(cur);
                        if cur > peak.get() {
                            peak.set(cur);
                        }
                        SimIo {
                            remaining_ticks: ticks,
                            pending_wakers,
                        }
                        .await;
                        in_flight.set(in_flight.get() - 1);
                        swept.borrow_mut().push(db.name());
                    }
                },
                Some(move || async move {
                    let cur = if_purge.get() + 1;
                    if_purge.set(cur);
                    if cur > pk_purge.get() {
                        pk_purge.set(cur);
                    }
                    SimIo {
                        remaining_ticks: 4,
                        pending_wakers: pw_purge,
                    }
                    .await;
                    if_purge.set(if_purge.get() - 1);
                    Ok::<String, &'static str>("queue: 2 done".to_string())
                }),
            )
        };
        let (result, concurrent_ticks) = drive_ticks(fut, &pending_wakers);
        assert_eq!(result, Ok(Some("queue: 2 done".to_string())));
        assert_eq!(in_flight.get(), 0);
        assert_eq!(peak.get(), 3);
        assert_eq!(concurrent_ticks, 5);
        assert!(concurrent_ticks < 3 + 5 + 4);
        assert_eq!(*swept.borrow(), vec!["LOGIN_A", "LOGIN_B"]);

        // A purge error must not cancel in-flight login sweeps and must still propagate after sweeps complete.
        let pending_wakers = Rc::new(RefCell::new(Vec::new()));
        let completed_sweeps = Rc::new(RefCell::new(Vec::new()));
        let fut = {
            let pending_wakers = pending_wakers.clone();
            let completed_sweeps = completed_sweeps.clone();
            let pw_purge = pending_wakers.clone();
            run_scheduled_maintenance(
                &login_dbs,
                move |db| {
                    let pending_wakers = pending_wakers.clone();
                    let completed_sweeps = completed_sweeps.clone();
                    let ticks = if db.name() == "LOGIN_A" { 3 } else { 4 };
                    async move {
                        SimIo {
                            remaining_ticks: ticks,
                            pending_wakers,
                        }
                        .await;
                        completed_sweeps.borrow_mut().push(db.name());
                    }
                },
                Some(move || async move {
                    SimIo {
                        remaining_ticks: 1,
                        pending_wakers: pw_purge,
                    }
                    .await;
                    Err::<String, &'static str>("shared_renderer unavailable")
                }),
            )
        };
        let (result, err_ticks) = drive_ticks(fut, &pending_wakers);
        assert_eq!(result, Err("shared_renderer unavailable"));
        assert_eq!(err_ticks, 4);
        assert_eq!(*completed_sweeps.borrow(), vec!["LOGIN_A", "LOGIN_B"]);

        // Empty login_dbs and absent purge_queue both work cleanly.
        let pending_wakers = Rc::new(RefCell::new(Vec::new()));
        let (none_res, none_ticks) = drive_ticks(
            run_scheduled_maintenance::<
                _,
                _,
                fn() -> std::future::Ready<std::result::Result<String, &'static str>>,
                _,
                &'static str,
            >(&[], |_| async {}, None),
            &pending_wakers,
        );
        assert_eq!(none_res, Ok(None));
        assert_eq!(none_ticks, 0);
    }

    /// The pages of a site with languages (#302, part 4-a): which path is which page in which language, what the
    /// manifest refuses, and the language a page is rendered in.
    #[cfg(feature = "locales")]
    mod languages {
        use super::*;
        use crate::{Dir, Locale, Prefix};

        /// A login flow in the site's languages (#302, 6-b), with closures without types: the language type is given once
        async fn no_member(_deps: Deps, _address: String) -> std::result::Result<LoggedIn, Reject> {
            Err(Reject::Forbidden)
        }
        fn login_in_languages() -> EmailLogin<WithPage, WithPage, Lang> {
            EmailLogin::new(crate::D1::binding("DB"), crate::Email::binding("MAIL"))
                .with_locale::<Lang>()
                .secret("LOGIN_KEY")
                .from_var("LOGIN_FROM")
                .ask(
                    Page::at("/login", article).until_deploy(),
                    |ctx, typed, next| {
                        ctx.invalid_page(&Article {
                            said: format!(
                                "{} {typed} {}",
                                ctx.locale().tag(),
                                next.map_or("-", |n| n.as_str())
                            ),
                        })
                    },
                )
                .code(
                    Page::at("/login/code", campaign).until_deploy(),
                    |ctx, why| {
                        assert!(matches!(why, crate::CodeRefused::Gone));
                        ctx.invalid_page_in_layout(LangField, |main| WithPart {
                            part: main.into_markup().0,
                        })
                    },
                )
                .message(|ctx, code| {
                    crate::LoginMessage::new(ctx.locale().tag(), code.digits().to_string())
                })
                .member(no_member)
                .then("/account")
        }
        fn login_without_language() -> EmailLogin<WithPage, WithPage> {
            EmailLogin::new(crate::D1::binding("DB"), crate::Email::binding("MAIL"))
                .secret("LOGIN_KEY")
                .from_var("LOGIN_FROM")
                .ask(
                    Page::at("/login", campaign).until_deploy(),
                    |_typed, _next| InvalidPage::of(&Fixed),
                )
                .code(Page::at("/login/code", campaign).until_deploy(), |_why| {
                    InvalidPage::of(&Fixed)
                })
                .message(|code| crate::LoginMessage::new("Your code", code.digits().to_string()))
                .member(no_member)
                .then("/account")
        }
        /// The code page and the page of `then` of a flow in each of the site's languages, and the default language's index
        fn targets(app: &App, flow: usize) -> (Vec<String>, Vec<String>, usize) {
            let urls = app.core.login_urls[flow]
                .0
                .get()
                .expect("made when the manifest is complete");
            let count = (app.core.locales.expect("languages").count)();
            let each = |at: &dyn Fn(Option<usize>) -> crate::LocalUrl| {
                (0..count)
                    .map(|index| at(Some(index)).as_str().to_string())
                    .collect()
            };
            (
                each(&|index| urls.code_at(index)),
                each(&|index| urls.then_at(index)),
                urls.default,
            )
        }
        fn texts(list: &[&str]) -> Vec<String> {
            list.iter().map(|text| text.to_string()).collect()
        }

        #[test]
        fn a_login_flow_shows_its_pages_and_writes_its_email_in_the_forms_language() {
            let flow = login_in_languages();
            let (_, ask) = flow.ask.as_ref().expect("given");
            let page = ask(
                crate::context::Login { locale: Lang::Ja },
                "aki",
                crate::LocalUrl::new("/ja/account").as_ref(),
            );
            assert_eq!(
                page.html,
                "<html lang=\"ja\" dir=\"ltr\"><head></head><body>ja aki /ja/account</body></html>"
            );
            let (_, code) = flow.code.as_ref().expect("given");
            let page = code(
                crate::context::Login { locale: Lang::Ar },
                crate::CodeRefused::Gone,
            );
            assert_eq!(
                page.html,
                format!(
                    "<html lang=\"ar\"><head></head><body>{}</body></html>",
                    field_of("ar")
                )
            );
            let message = (flow.message.as_ref().expect("given"))(
                crate::context::Login { locale: Lang::Ja },
                &crate::LoginCode::new("123456".into(), 10),
            );
            assert_eq!(
                (message.subject.as_str(), message.text.as_str()),
                ("ja", "123456")
            );
            assert_eq!(
                (
                    <Lang as LoginLocale>::login_index(Lang::En),
                    <Lang as LoginLocale>::login_index(Lang::Ar),
                    <NoLocale as LoginLocale>::login_index(())
                ),
                (Some(0), Some(2), None)
            );
            assert!(crate::locale::rendering_is_empty());
        }

        #[test]
        fn a_login_flow_sends_the_browser_to_its_pages_in_the_forms_language() {
            // In the site's languages: the code page and the page of `then` in each language, in the order of Lang::ALL
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .guest_redirect("/login")
                    .email_login(login_in_languages())
                    .page(Page::at("/account", article).until_deploy()),
            );
            assert_eq!(
                targets(&app, 0),
                (
                    texts(&["/login/code", "/ja/login/code", "/ar/login/code"]),
                    texts(&["/account", "/ja/account", "/ar/account"]),
                    0
                )
            );
            // The form's language (its index), and none: the default language's
            let urls = app.core.login_urls[0].0.get().expect("made");
            let at = |index| {
                (
                    urls.code_at(index).as_str().to_string(),
                    urls.then_at(index).as_str().to_string(),
                )
            };
            assert_eq!(
                [at(Some(1)), at(Some(2)), at(None)].map(|(code, then)| format!("{code} {then}")),
                [
                    "/ja/login/code /ja/account",
                    "/ar/login/code /ar/account",
                    "/login/code /account"
                ]
            );
            // Without with_locale: the default language's pages, the same in each (a site with a prefix on every language too)
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .email_login(login_without_language())
                    .page(Page::at("/account", campaign).until_deploy()),
            );
            assert_eq!(
                targets(&app, 0),
                (
                    texts(&["/en/login/code", "/ja/login/code"]),
                    texts(&["/en/account", "/ja/account"]),
                    0
                )
            );
            let urls = app.core.login_urls[0].0.get().expect("made");
            assert_eq!(
                (
                    urls.code_at(None).as_str().to_string(),
                    urls.then_at(None).as_str().to_string()
                ),
                ("/en/login/code".to_string(), "/en/account".to_string())
            );
            // A page of `then` marked .unlocalized() on a site with a prefix on every language: at its path, with no prefix
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .email_login(login_without_language().then("/status"))
                    .page(Page::at("/status", status).until_deploy().unlocalized()),
            );
            assert_eq!(targets(&app, 0).1, texts(&["/status", "/status"]));
            // A page of `then` added before the flow, marked .unlocalized(), or in some languages, and a path that is no page
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(Page::at("/status", fixed).until_deploy().unlocalized())
                    .email_login(login_in_languages().then("/status")),
            );
            assert_eq!(
                targets(&app, 0).1,
                texts(&["/status", "/status", "/status"])
            );
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_in_languages().then("/campaign"))
                    .page(
                        Page::at("/campaign", campaign)
                            .until_deploy()
                            .only_in([Lang::Ja]),
                    ),
            );
            assert_eq!(
                targets(&app, 0).1,
                texts(&["/ja/campaign", "/ja/campaign", "/ja/campaign"])
            );
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_in_languages().then("/nowhere")),
            );
            assert_eq!(
                targets(&app, 0).1,
                texts(&["/nowhere", "/nowhere", "/nowhere"])
            );
            // `then` with a query and a fragment: the page is found by its path, and they are kept (#416)
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_in_languages().then("/account?tab=settings#top"))
                    .page(Page::at("/account", article).until_deploy()),
            );
            assert_eq!(
                targets(&app, 0).1,
                texts(&[
                    "/account?tab=settings#top",
                    "/ja/account?tab=settings#top",
                    "/ar/account?tab=settings#top"
                ])
            );
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .email_login(login_without_language().then("/account?tab=settings"))
                    .page(Page::at("/account", campaign).until_deploy()),
            );
            assert_eq!(
                targets(&app, 0).1,
                texts(&["/en/account?tab=settings", "/ja/account?tab=settings"])
            );
        }

        /// The login code for languages is set by `App::guest_redirect` and `App::email_login`: a site with languages that
        /// calls neither does not have it in its Worker (#416). Each one alone, both in either order, and a flow without
        /// `with_locale`, work as before
        #[test]
        fn only_a_site_with_a_login_page_or_flow_has_the_login_code_for_languages() {
            let guest = |app: &App, path: &str| {
                app.guest_location(path, path)
                    .map(|to| to.map_err(|_| "loop"))
            };
            let login_page = || app().page(Page::at("/login", article).until_deploy());
            // Neither: nothing to prepare, and a guest gets 401
            let neither = __erase_app(app());
            assert!(
                neither.core.prepare_login.is_none()
                    && neither.core.make_login.is_none()
                    && neither.core.login_hooks.is_none()
            );
            assert_eq!(guest(&neither, "/ja/articles/1"), None);
            // The login page alone: in the language of the page the guest opened
            let page_only = __erase_app(login_page().guest_redirect("/login"));
            assert!(
                page_only.core.prepare_login.is_some()
                    && page_only.core.make_login.is_some()
                    && page_only.core.login_hooks.is_some()
            );
            assert_eq!(
                guest(&page_only, "/ja/articles/1"),
                Some(Ok("/ja/login?next=/ja/articles/1".to_string()))
            );
            // A flow alone: its pages in each language, and no login page
            let flow_only =
                __erase_app(app().email_login(login_in_languages().then("/articles/1")));
            assert!(
                flow_only.core.prepare_login.is_some()
                    && flow_only.core.make_login.is_none()
                    && flow_only.core.login_hooks.is_some()
            );
            assert_eq!(
                targets(&flow_only, 0).1,
                texts(&["/articles/1", "/ja/articles/1", "/ar/articles/1"])
            );
            assert_eq!(guest(&flow_only, "/ja/articles/1"), None);
            // Both, in either order, and a flow without with_locale
            let both = [
                __erase_app(
                    app()
                        .guest_redirect("/login")
                        .email_login(login_in_languages().then("/articles/1")),
                ),
                __erase_app(
                    app()
                        .email_login(login_in_languages().then("/articles/1"))
                        .guest_redirect("/login"),
                ),
            ];
            for app in &both {
                assert_eq!(
                    targets(app, 0).1,
                    texts(&["/articles/1", "/ja/articles/1", "/ar/articles/1"])
                );
                assert_eq!(
                    guest(app, "/ar/articles/1"),
                    Some(Ok("/ar/login?next=/ar/articles/1".to_string()))
                );
            }
            let without = __erase_app(
                app()
                    .email_login(login_without_language().then("/articles/1"))
                    .guest_redirect("/login"),
            );
            assert_eq!(
                without.core.login_urls[0]
                    .0
                    .get()
                    .expect("made")
                    .then_at(None)
                    .as_str(),
                "/articles/1"
            );
            assert_eq!(
                guest(&without, "/ja/articles/1"),
                Some(Ok("/ja/login?next=/ja/articles/1".to_string()))
            );
        }

        #[test]
        fn a_page_of_then_generated_from_a_list_is_in_a_language_its_url_was_written_in() {
            // A site with a prefix on every language: the record of the languages each URL of the list was written in
            let listed = |then: &'static str| {
                __erase_app(
                    App::new(&GENERATED)
                        .locales::<Prefixed>()
                        .email_login(login_without_language().then(then))
                        .page(Page::at("/posts/{slug}", campaign).prerender_each(|| {
                            vec![
                                "/en/posts/a".into(),
                                "/en/posts/b".into(),
                                "/ja/posts/b/".into(),
                            ]
                        })),
                )
            };
            let record = hermet_syntax::langs_record::write(
                2,
                &[
                    ("/posts/a".to_string(), 0b01),
                    ("/posts/b".to_string(), 0b01),
                    ("/posts/b/".to_string(), 0b10),
                ]
                .into_iter()
                .collect(),
            )
            .unwrap();
            // The manifest is made without the record, which is read when the browser is sent there
            crate::locale::set_record(None);
            let (only_english, both) = (listed("/posts/a?from=login"), listed("/posts/b"));
            crate::locale::set_record(Some(record));
            // In English only: the English page from a Japanese form. In both: the form's language, as the list wrote it
            assert_eq!(
                targets(&only_english, 0).1,
                texts(&["/en/posts/a?from=login", "/en/posts/a?from=login"])
            );
            assert_eq!(targets(&both, 0).1, texts(&["/en/posts/b", "/ja/posts/b/"]));
            // In no language, and a record that cannot be read: as written, where the Gate answers as for any visit
            assert_eq!(
                targets(&listed("/posts/z"), 0).1,
                texts(&["/posts/z", "/posts/z"])
            );
            crate::locale::set_record(None);
            assert_eq!(
                targets(&listed("/posts/a"), 0).1,
                texts(&["/posts/a", "/posts/a"])
            );
            // A site whose default language has no prefix: the record has the URLs of `then`. In Japanese only: the
            // Japanese page, not the default language's URL, a 404
            let unprefixed = |then: &'static str| {
                __erase_app(
                    App::new(&GENERATED)
                        .locales::<Lang>()
                        .email_login(login_in_languages().then(then))
                        .page(Page::at("/articles/{id}", article).prerender_each(|| {
                            vec![
                                "/ja/articles/1".into(),
                                "/articles/2".into(),
                                "/ja/articles/2".into(),
                            ]
                        })),
                )
            };
            let (only_japanese, two, folder) = (
                unprefixed("/articles/1#top"),
                unprefixed("/articles/2?from=login"),
                unprefixed("/articles/1/"),
            );
            crate::locale::set_record(Some(
                hermet_syntax::langs_record::write(
                    3,
                    &[
                        ("/articles/1".to_string(), 0b010),
                        ("/articles/2".to_string(), 0b011),
                    ]
                    .into_iter()
                    .collect(),
                )
                .unwrap(),
            ));
            assert_eq!(
                targets(&only_japanese, 0).1,
                texts(&[
                    "/ja/articles/1#top",
                    "/ja/articles/1#top",
                    "/ja/articles/1#top"
                ])
            );
            assert_eq!(
                targets(&two, 0).1,
                texts(&[
                    "/articles/2?from=login",
                    "/ja/articles/2?from=login",
                    "/articles/2?from=login"
                ])
            );
            // `then` written as a folder: the same page
            assert_eq!(
                targets(&folder, 0).1,
                texts(&["/ja/articles/1", "/ja/articles/1", "/ja/articles/1"])
            );
            // No record: as written
            crate::locale::set_record(None);
            assert_eq!(
                targets(&only_japanese, 0).1,
                texts(&["/articles/1#top", "/articles/1#top", "/articles/1#top"])
            );
        }

        #[test]
        fn a_guest_is_sent_to_the_login_page_in_the_language_of_the_page_they_opened() {
            let app = __erase_app(
                app()
                    .guest_redirect("/login")
                    .email_login(login_in_languages()),
            );
            let to = |path: &str, next: &str| {
                app.guest_location(path, next)
                    .map(|to| to.map_err(|_| "loop"))
            };
            assert_eq!(
                to("/ja/articles/1", "/ja/articles/1?sort=new"),
                Some(Ok("/ja/login?next=/ja/articles/1%3Fsort%3Dnew".to_string()))
            );
            assert_eq!(
                to("/articles/1", "/articles/1"),
                Some(Ok("/login?next=/articles/1".to_string()))
            );
            assert_eq!(
                to("/ar/articles/1", "/ar/articles/1"),
                Some(Ok("/ar/login?next=/ar/articles/1".to_string()))
            );
            // From a page marked .unlocalized(), and from a path that is no page: the default language's
            assert_eq!(
                to("/status", "/status"),
                Some(Ok("/login?next=/status".to_string()))
            );
            // The login page itself, in any language, with only_for: no redirect back to it
            assert_eq!(to("/ja/login", "/ja/login"), Some(Err("loop")));
            assert_eq!(to("/login", "/login"), Some(Err("loop")));
            // The link an Island shows: none on the login page itself, in any language
            assert_eq!(
                app.login_link("/ja/login", "/ja/login?next=/ja/account"),
                None
            );
            assert_eq!(
                app.login_link("/ar/articles/1", "/ar/articles/1")
                    .map(|u| u.as_str().to_string())
                    .as_deref(),
                Some("/ar/login?next=/ar/articles/1")
            );
            // A form: one path for every language. Its page shown again on the login page in Japanese gets no link to it
            let origin = "https://example.com";
            assert_eq!(
                app.form_login_link(
                    "/login",
                    "/login",
                    false,
                    Some("https://example.com/ja/login"),
                    origin
                ),
                None
            );
            assert_eq!(
                app.form_login_link(
                    "/cart",
                    "/cart",
                    false,
                    Some("https://example.com/ja/login"),
                    origin
                ),
                None
            );
            // The login form itself, sent from another page (a form in a sidebar): its page shown again is the login page
            assert_eq!(
                app.form_login_link(
                    "/login",
                    "/login",
                    false,
                    Some("https://example.com/ja/articles/1"),
                    origin
                ),
                None
            );
            assert_eq!(
                app.form_login_link(
                    "/cart",
                    "/cart",
                    false,
                    Some("https://example.com/ja/articles/1"),
                    origin
                )
                .map(|u| u.as_str().to_string())
                .as_deref(),
                Some("/ja/login?next=/ja/articles/1")
            );
            // The login page of a form with only_for: from the path of the page the form was sent from (the body is not read)
            assert_eq!(
                app.login_page_for("/ja/articles/1")
                    .map(|u| u.as_str().to_string())
                    .as_deref(),
                Some("/ja/login")
            );
            // A prefix on every language: the default language's has one too
            let prefixed = __erase_app(
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .guest_redirect("/login")
                    .page(Page::at("/login", campaign).until_deploy())
                    .page(Page::at("/status", status).until_deploy().unlocalized()),
            );
            let to = |path: &str| {
                prefixed
                    .guest_location(path, path)
                    .map(|to| to.map_err(|_| "loop"))
            };
            assert_eq!(
                to("/status"),
                Some(Ok("/en/login?next=/status".to_string()))
            );
            assert_eq!(
                to("/ja/status"),
                Some(Ok("/en/login?next=/ja/status".to_string())),
                "no page there: the default language's"
            );
            assert_eq!(to("/en/login"), Some(Err("loop")));
            // Without a login page: 401
            assert!(__erase_app(self::app())
                .guest_location("/ja/articles/1", "/ja/articles/1")
                .is_none());
        }

        #[test]
        #[should_panic(
            expected = "App::guest_redirect: /ja/login starts with the prefix of the language ja. On a site with languages, write the path without a language (/login)"
        )]
        fn a_login_page_with_a_languages_prefix_stops() {
            let _ = __erase_app(app().guest_redirect("/ja/login"));
        }

        #[test]
        #[should_panic(
            expected = "EmailLogin::then: /ja/account starts with the prefix of the language ja. On a site with languages, write the path without a language (/account)"
        )]
        fn a_page_of_then_with_a_languages_prefix_stops() {
            let _ = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_in_languages().then("/ja/account")),
            );
        }

        #[test]
        #[should_panic(expected = "EmailLogin::then: /ja/account starts with the prefix")]
        fn a_page_of_then_with_a_languages_prefix_stops_without_with_locale() {
            let _ = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_without_language().then("/ja/account")),
            );
        }

        #[test]
        #[should_panic(expected = "EmailLogin::with_locale comes after message here")]
        fn with_locale_after_message_stops() {
            let _ = EmailLogin::new(crate::D1::binding("DB"), crate::Email::binding("MAIL"))
                .message(|code| crate::LoginMessage::new("Your code", code.digits().to_string()))
                .with_locale::<Lang>();
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Lang {
            En,
            Ja,
            Ar,
        }
        impl Locale for Lang {
            const ALL: &'static [Self] = &[Lang::En, Lang::Ja, Lang::Ar];
            const DEFAULT: Self = Lang::En;
            fn tag(self) -> &'static str {
                match self {
                    Lang::En => "en",
                    Lang::Ja => "ja",
                    Lang::Ar => "ar",
                }
            }
            fn prefix(self) -> Option<Prefix> {
                const JA: Prefix = Prefix::new("ja");
                const AR: Prefix = Prefix::new("ar");
                match self {
                    Lang::En => None,
                    Lang::Ja => Some(JA),
                    Lang::Ar => Some(AR),
                }
            }
            fn dir(self) -> Dir {
                if self == Lang::Ar {
                    Dir::Rtl
                } else {
                    Dir::Ltr
                }
            }
        }

        /// A document whose `<html>` writes `{hermet:lang}` and `{hermet:dir}`, with what the page's context says
        struct Article {
            said: String,
        }
        impl crate::Islands for Article {
            const PAGE_LANGUAGE: u8 = hermet_syntax::PAGE_LANGUAGE_PLACEHOLDER;
        }
        impl crate::DocumentTemplate for Article {}
        impl crate::Template for Article {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<html lang=\"");
                out.push_str(crate::locale::__page_lang());
                out.push_str("\" dir=\"");
                out.push_str(crate::locale::__page_dir());
                out.push_str("\"><head></head><body>");
                out.push_str(&self.said);
                out.push_str("</body></html>");
            }
        }
        async fn article(ctx: context::BundledPage<Lang>) -> crate::Result<Article> {
            Ok(Article {
                said: format!("{} {}", ctx.locale().tag(), ctx.url().as_str()),
            })
        }
        async fn campaign() -> crate::Result<Article> {
            Ok(Article {
                said: "campaign".into(),
            })
        }

        /// A document that writes its language as text
        struct Fixed;
        impl crate::Islands for Fixed {
            const PAGE_LANGUAGE: u8 = hermet_syntax::PAGE_LANGUAGE_WRITTEN;
        }
        impl crate::DocumentTemplate for Fixed {}
        impl crate::Template for Fixed {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<html lang=\"en\"><head></head><body>status</body></html>");
            }
        }
        async fn fixed() -> crate::Result<Fixed> {
            Ok(Fixed)
        }

        fn app() -> App<Lang> {
            App::new(&GENERATED)
                .locales()
                .page(Page::at("/articles/{id}", article).until_deploy())
                .page(
                    Page::at("/campaign", campaign)
                        .cache(Cache::Ttl(60))
                        .keep_across_deploys(1)
                        .only_in([Lang::Ja]),
                )
                .page(Page::at("/status", fixed).until_deploy().unlocalized())
        }

        fn resolved<'a>(app: &'a App, path: &str, accept: Option<&str>) -> ResolvedGet<'a> {
            let mut read = || Ok(accept.map(str::to_string));
            resolve_get(app, path, Some(&mut read)).unwrap()
        }

        fn rendered(html: Option<crate::Result<Option<Closed>>>) -> String {
            let mut out = String::new();
            crate::TextValue::write_text(&html.unwrap().unwrap().unwrap().0, &mut out);
            out
        }

        #[test]
        fn each_page_is_at_the_path_of_each_of_its_languages() {
            let app = __erase_app(app());
            assert!(
                matches!(resolved(&app, "/articles/1", None), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "en")
            );
            assert!(
                matches!(resolved(&app, "/ja/articles/1", None), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "ja")
            );
            assert!(
                matches!(resolved(&app, "/ar/articles/1", None), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "ar" && l.dir == "rtl")
            );
            // A page in Japanese only, kept across deploys: the path of another language is a 404 before the cache is
            // looked up (the Gate routes first), so a page kept from a deploy when it was in English is not served there
            assert!(
                matches!(resolved(&app, "/ja/campaign", None), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "ja")
            );
            assert!(matches!(
                resolved(&app, "/campaign", None),
                ResolvedGet::LocaleNotFound
            ));
            assert!(matches!(
                resolved(&app, "/ar/campaign", None),
                ResolvedGet::LocaleNotFound
            ));
            // One page, at its path only
            assert!(
                matches!(resolved(&app, "/status", None), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "en")
            );
            assert!(matches!(
                resolved(&app, "/ja/status", None),
                ResolvedGet::LocaleNotFound
            ));
        }

        #[test]
        fn pages_of_different_languages_are_each_rendered_in_their_own() {
            let app = __erase_app(app());
            let shared = || Shared {
                env: None,
                names: Default::default(),
            };
            // Three requests whose loads are called one after the other, and whose pages are rendered afterwards, in
            // another order: each keeps the language it was called in
            let load_in = app
                .core
                .load_in
                .expect("a site with languages calls a load in its language");
            let resolve_page = |path: &str| match resolve_get(&app, path, None).unwrap() {
                ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                    (page, params, locale)
                }
                _ => panic!("{path} is a page"),
            };
            let (page_ja, params_ja, locale_ja) = resolve_page("/ja/articles/1");
            let (page_ar, params_ar, locale_ar) = resolve_page("/ar/articles/1");
            let (page_en, params_en, locale_en) = resolve_page("/articles/1");
            let ja = load_in(
                locale_ja,
                "/ja/articles/1",
                &Default::default(),
                &page_ja.body.load,
                shared(),
                params_ja,
                None,
            );
            let ar = load_in(
                locale_ar,
                "/ar/articles/1",
                &Default::default(),
                &page_ar.body.load,
                shared(),
                params_ar,
                None,
            );
            let en = load_in(
                locale_en,
                "/articles/1",
                &Default::default(),
                &page_en.body.load,
                shared(),
                params_en,
                None,
            );
            assert_eq!(
                (
                    crate::locale::page_locale(),
                    crate::locale::rendering_is_empty()
                ),
                (None, true),
                "nothing is left set between requests"
            );
            assert_eq!(
                rendered(crate::prerender::finished(ar)),
                "<html lang=\"ar\" dir=\"rtl\"><head></head><body>ar /ar/articles/1</body></html>"
            );
            assert_eq!(
                rendered(crate::prerender::finished(en)),
                "<html lang=\"en\" dir=\"ltr\"><head></head><body>en /articles/1</body></html>"
            );
            assert_eq!(
                rendered(crate::prerender::finished(ja)),
                "<html lang=\"ja\" dir=\"ltr\"><head></head><body>ja /ja/articles/1</body></html>"
            );
            assert!(crate::locale::rendering_is_empty());
        }

        /// English by default, with a prefix on every language (`/en/…`, `/ja/…`)
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Prefixed {
            En,
            Ja,
        }
        impl Locale for Prefixed {
            const ALL: &'static [Self] = &[Prefixed::En, Prefixed::Ja];
            const DEFAULT: Self = Prefixed::En;
            fn tag(self) -> &'static str {
                match self {
                    Prefixed::En => "en",
                    Prefixed::Ja => "ja",
                }
            }
            fn prefix(self) -> Option<Prefix> {
                const EN: Prefix = Prefix::new("en");
                const JA: Prefix = Prefix::new("ja");
                Some(if self == Prefixed::En { EN } else { JA })
            }
            fn dir(self) -> Dir {
                Dir::Ltr
            }
        }
        async fn status(ctx: context::BundledPage<Prefixed>) -> crate::Result<Article> {
            Ok(Article {
                said: format!("{} {}", ctx.locale().tag(), ctx.url().as_str()),
            })
        }

        fn out_dir(name: &str) -> std::path::PathBuf {
            let out = std::env::temp_dir()
                .join(format!("hermet-languages-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&out);
            std::fs::create_dir_all(&out).unwrap();
            out
        }

        fn read(out: &std::path::Path, file: &str) -> String {
            std::fs::read_to_string(out.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
        }

        /// A page generated at build time is written in each of its languages (#302): `.prerender()` at the URL of each
        /// of the page's languages, and each URL of a list in the language it names, with the language and the URL its
        /// load reads and its template writes. The default language without a prefix needs no record
        #[test]
        fn a_generated_page_is_written_in_the_language_of_each_url() {
            static WITH_ORIGIN: crate::Generated = crate::Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: &[],
                public_origin: Some("https://example.com"),
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            };
            let out = out_dir("written");
            let record = out.join("record.bin");
            let app = __erase_app(
                App::new(&WITH_ORIGIN)
                    .locales::<Lang>()
                    .page(
                        Page::at("/about", campaign)
                            .prerender()
                            .only_in([Lang::Ja, Lang::Ar]),
                    )
                    .page(Page::at("/", campaign).prerender())
                    .page(Page::at("/articles/{id}", article).prerender_each(|| {
                        vec![
                            "/articles/1".into(),
                            "/ja/articles/1".into(),
                            "/ar/articles/2/".into(),
                        ]
                    })),
            );
            assert_eq!(app.write_prerendered_with(&out, Some(&record)), Ok(8));
            assert!(!out.join("about.html").exists(), "not in English");
            assert_eq!(read(&out, "ja/about.html"), "<html lang=\"ja\" dir=\"ltr\"><head><link rel=\"canonical\" href=\"https://example.com/ja/about\"><link rel=\"alternate\" hreflang=\"ja\" href=\"https://example.com/ja/about\"><link rel=\"alternate\" hreflang=\"ar\" href=\"https://example.com/ar/about\"></head><body>campaign</body></html>\n");
            assert!(read(&out, "ar/about.html").starts_with("<html lang=\"ar\" dir=\"rtl\">"));
            // The top page of a language is /ja
            assert!(
                read(&out, "index.html").starts_with("<html lang=\"en\"")
                    && read(&out, "ja.html").starts_with("<html lang=\"ja\"")
                    && read(&out, "ar.html").contains("dir=\"rtl\"")
            );
            // The load reads the URL's language and the URL itself; a URL that ends with / is a folder
            assert!(read(&out, "articles/1.html").contains("<body>en /articles/1</body>"));
            assert!(read(&out, "ja/articles/1.html").contains("<body>ja /ja/articles/1</body>"));
            assert!(
                read(&out, "ar/articles/2/index.html").contains("<body>ar /ar/articles/2/</body>")
            );
            assert!(
                !out.join("ja/articles/2.html").exists() && !out.join("articles/2.html").exists(),
                "only the URLs of the list"
            );
            // The sitemap lists the URLs that were written, each in its language
            let sitemap = read(&out, "sitemap.xml");
            for url in [
                "https://example.com/ja/about",
                "https://example.com/ar/about",
                "https://example.com/",
                "https://example.com/ja",
                "https://example.com/articles/1",
                "https://example.com/ja/articles/1",
                "https://example.com/ar/articles/2/",
            ] {
                assert!(
                    sitemap.contains(&format!("<loc>{url}</loc>")),
                    "{url}: {sitemap}"
                );
            }
            assert!(!sitemap.contains("https://example.com/about<"));
            // The default language has no prefix: its URL is the path, and no record is needed
            assert!(!record.exists());
            let _ = std::fs::remove_dir_all(&out);
        }

        /// The `hreflang` links of a written page, as `(hreflang, path on the public origin)`
        fn languages_named(out: &std::path::Path, file: &str) -> Vec<(String, String)> {
            let html = read(out, file);
            html.split("<link rel=\"alternate\" hreflang=\"")
                .skip(1)
                .map(|link| {
                    let (language, rest) =
                        link.split_once("\" href=\"https://example.com").unwrap();
                    (
                        language.to_string(),
                        rest.split_once("\">").unwrap().0.to_string(),
                    )
                })
                .collect()
        }

        fn named(links: &[(&str, &str)]) -> Vec<(String, String)> {
            links
                .iter()
                .map(|(language, path)| (language.to_string(), path.to_string()))
                .collect()
        }

        static WITH_ORIGIN: crate::Generated = crate::Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: Some("https://example.com"),
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };

        /// A generated page names the languages it is written in (#382), itself among them, and no other: never a guess
        #[test]
        fn a_generated_page_names_the_languages_it_is_written_in() {
            async fn by_hand(_ctx: context::BundledPage<Lang>) -> crate::Result<ByHand> {
                Ok(ByHand)
            }
            struct ByHand;
            impl crate::Islands for ByHand {}
            impl crate::DocumentTemplate for ByHand {}
            impl crate::Template for ByHand {
                fn __hermet_render(&self, out: &mut String) {
                    out.push_str("<html><head><link hreflang=\"fr\" rel=\"alternate\" href=\"https://example.fr/\"></head><body></body></html>");
                }
            }
            let out = out_dir("alternates");
            let app = __erase_app(
                App::new(&WITH_ORIGIN)
                    .locales::<Lang>()
                    .page(Page::at("/", article).prerender())
                    // Written in another order than the languages are declared in; 2 has no page in the default language,
                    // 3 is in one language only, and 4 is a folder in one language and a file in the other
                    .page(Page::at("/articles/{id}", article).prerender_each(|| {
                        [
                            "/ar/articles/1",
                            "/ja/articles/1",
                            "/articles/1",
                            "/ar/articles/2",
                            "/ja/articles/2",
                            "/ja/articles/3",
                            "/articles/4/",
                            "/ja/articles/4",
                        ]
                        .map(String::from)
                        .into()
                    }))
                    // Its languages are at the same path in two pages of the manifest
                    .page(Page::at("/split", article).prerender().only_in([Lang::En]))
                    // Another address than its own, and none
                    .page(
                        Page::at("/copy", article)
                            .prerender()
                            .canonical(|_| Url::local("/split")),
                    )
                    .page(Page::at("/hidden", article).prerender().canonical(|_| None))
                    .page(Page::at("/one", campaign).prerender().unlocalized())
                    .page(Page::at("/by-hand", by_hand).prerender())
                    // Rendered on request: no page is written, and no other page names it
                    .page(Page::at("/live", article).cache(Cache::None)),
            );
            app.write_prerendered_with(&out, None).unwrap();
            let all = |path: &str, top: &str| {
                named(&[
                    ("en", path),
                    ("ja", &format!("/ja{top}")),
                    ("ar", &format!("/ar{top}")),
                    ("x-default", path),
                ])
            };
            // Every page of a set names the same set
            for file in ["index.html", "ja.html", "ar.html"] {
                assert_eq!(languages_named(&out, file), all("/", ""), "{file}");
            }
            for file in [
                "articles/1.html",
                "ja/articles/1.html",
                "ar/articles/1.html",
            ] {
                assert_eq!(
                    languages_named(&out, file),
                    all("/articles/1", "/articles/1"),
                    "{file}"
                );
            }
            // Not in the default language: no x-default, and no other language stands in for it
            for file in ["ja/articles/2.html", "ar/articles/2.html"] {
                assert_eq!(
                    languages_named(&out, file),
                    named(&[("ja", "/ja/articles/2"), ("ar", "/ar/articles/2")]),
                    "{file}"
                );
            }
            // The URL each was written at
            for file in ["articles/4/index.html", "ja/articles/4.html"] {
                assert_eq!(
                    languages_named(&out, file),
                    named(&[
                        ("en", "/articles/4/"),
                        ("ja", "/ja/articles/4"),
                        ("x-default", "/articles/4/")
                    ]),
                    "{file}"
                );
            }
            for file in [
                "ja/articles/3.html",
                "split.html",
                "copy.html",
                "ja/copy.html",
                "hidden.html",
                "ja/hidden.html",
                "one.html",
            ] {
                assert_eq!(languages_named(&out, file), [], "{file}");
            }
            // The site's own list is left as it is, and nothing is added to it
            assert_eq!(read(&out, "ja/by-hand.html"), "<html><head><link hreflang=\"fr\" rel=\"alternate\" href=\"https://example.fr/\"><link rel=\"canonical\" href=\"https://example.com/ja/by-hand\"></head><body></body></html>\n");
            // Each page's canonical URL is its own, and every URL named is in the sitemap
            assert!(read(&out, "ja/articles/1.html").contains("<link rel=\"canonical\" href=\"https://example.com/ja/articles/1\"><link rel=\"alternate\""));
            let sitemap = read(&out, "sitemap.xml");
            for file in [
                "ja.html",
                "ja/articles/1.html",
                "ja/articles/2.html",
                "ja/articles/4.html",
            ] {
                for (_, path) in languages_named(&out, file) {
                    assert!(
                        sitemap.contains(&format!("<loc>https://example.com{path}</loc>")),
                        "{path}: {sitemap}"
                    );
                }
            }
            let _ = std::fs::remove_dir_all(&out);
        }

        #[test]
        fn a_generated_page_names_no_language_without_a_public_origin_or_when_a_language_has_two_urls(
        ) {
            let out = out_dir("alternates-none");
            let site = |generated| {
                App::new(generated).locales::<Lang>().page(
                    Page::at("/articles/{id}", article).prerender_each(|| {
                        ["/articles/1", "/ja/articles/1", "/ja/articles/1/"]
                            .map(String::from)
                            .into()
                    }),
                )
            };
            __erase_app(site(&GENERATED))
                .write_prerendered_with(&out.join("no-origin"), None)
                .unwrap();
            assert!(!read(&out, "no-origin/articles/1.html").contains("<link"));
            __erase_app(site(&WITH_ORIGIN))
                .write_prerendered_with(&out.join("twice"), None)
                .unwrap();
            for file in [
                "twice/articles/1.html",
                "twice/ja/articles/1.html",
                "twice/ja/articles/1/index.html",
            ] {
                assert_eq!(languages_named(&out, file), [], "{file}");
            }
            let _ = std::fs::remove_dir_all(&out);
        }

        /// Page::canonical is asked once for each URL, so the head and the sitemap have one answer, also from a function
        /// that would give another the next time
        #[test]
        fn the_canonical_url_of_a_generated_page_is_asked_once() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static ASKED: AtomicUsize = AtomicUsize::new(0);
            let out = out_dir("canonical-once");
            // Its own address the first time for each of the two URLs, and none after that
            let app = __erase_app(
                App::new(&WITH_ORIGIN).locales::<Lang>().page(
                    Page::at("/about", article)
                        .prerender()
                        .only_in([Lang::En, Lang::Ja])
                        .canonical(|_| match ASKED.fetch_add(1, Ordering::Relaxed) {
                            0 => Url::local("/about"),
                            1 => Url::local("/ja/about"),
                            _ => None,
                        }),
                ),
            );
            app.write_prerendered_with(&out, None).unwrap();
            assert_eq!(ASKED.load(Ordering::Relaxed), 2);
            let sitemap = read(&out, "sitemap.xml");
            for (file, path) in [("about.html", "/about"), ("ja/about.html", "/ja/about")] {
                assert!(
                    read(&out, file).contains(&format!(
                        "<link rel=\"canonical\" href=\"https://example.com{path}\">"
                    )),
                    "{file}"
                );
                assert_eq!(
                    languages_named(&out, file),
                    named(&[
                        ("en", "/about"),
                        ("ja", "/ja/about"),
                        ("x-default", "/about")
                    ]),
                    "{file}"
                );
                assert!(
                    sitemap.contains(&format!("<loc>https://example.com{path}</loc>")),
                    "{sitemap}"
                );
            }
            let _ = std::fs::remove_dir_all(&out);
        }

        /// With a prefix on every language, x-default is the default language's page, not the path that redirects
        #[test]
        fn x_default_is_the_default_languages_page_on_a_site_with_a_prefix_on_every_language() {
            let out = out_dir("alternates-prefixed");
            let app = __erase_app(
                App::new(&WITH_ORIGIN)
                    .locales::<Prefixed>()
                    .page(Page::at("/about", status).prerender()),
            );
            app.write_prerendered_with(&out, Some(&out.join("record.bin")))
                .unwrap();
            for file in ["en/about.html", "ja/about.html"] {
                assert_eq!(
                    languages_named(&out, file),
                    named(&[
                        ("en", "/en/about"),
                        ("ja", "/ja/about"),
                        ("x-default", "/en/about")
                    ]),
                    "{file}"
                );
            }
            let _ = std::fs::remove_dir_all(&out);
        }

        /// The page at `path`, rendered as the Shared Renderer does, its languages written into it: the `hreflang` links,
        /// as `(hreflang, path on the public origin)`, and why none was written, for languages that cannot be right
        fn rendered_at(app: &App, path: &str) -> (Vec<(String, String)>, Option<String>) {
            let ResolvedGet::Matched(GetRoute::Page(page), params, Some(locale)) =
                resolve_get(app, path, None).unwrap()
            else {
                panic!("{path} is a page")
            };
            let origin = app.core.generated.public_origin;
            let canonical = page.canonical_url(origin, path, &params);
            let at = RenderedPage {
                hooks: app.core.locales.unwrap(),
                page,
                locale,
                path,
                origin,
                canonical: canonical.as_deref(),
            };
            let said = std::sync::Arc::<crate::locale::Available>::default();
            let load = app.core.load_in.unwrap()(
                Some(locale),
                path,
                &said,
                &page.body.load,
                Shared {
                    env: None,
                    names: Default::default(),
                },
                params,
                None,
            );
            let html = match crate::prerender::finished(load).unwrap().unwrap() {
                Some(html) => html.0.into_html(),
                None => return (Vec::new(), None),
            };
            let why = said.said().and_then(|said| available_urls(at, &said).err());
            let html = said.write(at, html).unwrap();
            let links = html
                .split("<link rel=\"alternate\" hreflang=\"")
                .skip(1)
                .map(|link| {
                    let (language, rest) =
                        link.split_once("\" href=\"https://example.com").unwrap();
                    (
                        language.to_string(),
                        rest.split_once('"').unwrap().0.to_string(),
                    )
                });
            (links.collect(), why)
        }

        /// A page rendered on request names the languages its `load` says it is available in (#515), with the rules of a
        /// generated page
        #[test]
        fn a_page_rendered_on_request_names_the_languages_its_load_says() {
            // The languages are in the path: /articles/en-ja is in English and Japanese
            async fn said(ctx: context::Page<Lang>) -> crate::Result<Option<Article>> {
                let id = ctx.params().require("id")?;
                let languages: Vec<Lang> = id.split('-').filter_map(Lang::from_tag).collect();
                match id {
                    "unsaid" => {}
                    // The last call wins, over a right list and over a wrong one
                    "again" => {
                        ctx.set_available_languages(&[]);
                        ctx.set_available_languages(Lang::ALL);
                        ctx.set_available_languages(&[Lang::Ja, Lang::En]);
                    }
                    "missing" => {
                        ctx.set_available_languages(Lang::ALL);
                        return Ok(None);
                    }
                    _ => ctx.set_available_languages(&languages),
                }
                Ok(Some(Article {
                    said: String::new(),
                }))
            }
            async fn every(ctx: context::BundledPage<Lang>) -> crate::Result<Article> {
                ctx.set_available_languages(Lang::ALL);
                Ok(Article {
                    said: String::new(),
                })
            }
            struct ByHand;
            impl crate::Islands for ByHand {}
            impl crate::DocumentTemplate for ByHand {}
            impl crate::Template for ByHand {
                fn __hermet_render(&self, out: &mut String) {
                    out.push_str("<html><head><link rel=\"alternate\" hreflang=\"fr\" href=\"https://example.com/fr\"></head><body></body></html>");
                }
            }
            async fn by_hand(ctx: context::Page<Lang>) -> crate::Result<ByHand> {
                ctx.set_available_languages(Lang::ALL);
                Ok(ByHand)
            }
            let site = |generated| {
                __erase_app(
                    App::new(generated)
                        .locales::<Lang>()
                        .page(Page::at("/", every).until_deploy())
                        .page(Page::at("/articles/{id}", said).cache(Cache::Ttl(60)))
                        .page(
                            Page::at("/some/{id}", said)
                                .cache(Cache::Ttl(60))
                                .only_in([Lang::En, Lang::Ja]),
                        )
                        .page(
                            Page::at("/copy", every)
                                .until_deploy()
                                .canonical(|_| Url::local("/")),
                        )
                        .page(
                            Page::at("/self", every)
                                .until_deploy()
                                .canonical(|_| Url::local("/self")),
                        )
                        .page(
                            Page::at("/hidden", every)
                                .until_deploy()
                                .canonical(|_| None),
                        )
                        .page(Page::at("/one", every).until_deploy().unlocalized())
                        .page(Page::at("/by-hand", by_hand).cache(Cache::None)),
                )
            };
            let app = site(&WITH_ORIGIN);
            let links = |path: &str| match rendered_at(&app, path) {
                (links, None) => links,
                (_, Some(why)) => panic!("{path}: {why}"),
            };
            // Every page of a set names the same set, also the top page, whose path in a language has no / at the end
            for path in ["/", "/ja", "/ar"] {
                assert_eq!(
                    links(path),
                    named(&[
                        ("en", "/"),
                        ("ja", "/ja"),
                        ("ar", "/ar"),
                        ("x-default", "/")
                    ]),
                    "{path}"
                );
            }
            for path in ["/articles/en-ja", "/ja/articles/en-ja"] {
                assert_eq!(
                    links(path),
                    named(&[
                        ("en", "/articles/en-ja"),
                        ("ja", "/ja/articles/en-ja"),
                        ("x-default", "/articles/en-ja")
                    ]),
                    "{path}"
                );
            }
            // In the order of the enum, whatever the order given; no x-default without the default language
            assert_eq!(
                links("/ja/articles/ar-ja"),
                named(&[("ja", "/ja/articles/ar-ja"), ("ar", "/ar/articles/ar-ja")])
            );
            assert_eq!(
                links("/articles/again"),
                named(&[
                    ("en", "/articles/again"),
                    ("ja", "/ja/articles/again"),
                    ("x-default", "/articles/again")
                ])
            );
            // None, and nothing wrong: one language, nothing said, a 404, another canonical URL or none, a page in no language
            for path in [
                "/articles/en",
                "/ja/articles/ja",
                "/articles/unsaid",
                "/articles/missing",
                "/copy",
                "/ja/copy",
                "/self",
                "/ja/self",
                "/hidden",
                "/one",
            ] {
                assert_eq!(links(path), [], "{path}");
            }
            // The site's own list is left as it is
            assert_eq!(links("/ja/by-hand"), named(&[("fr", "/fr")]));
            // What cannot be right writes no link, and says why, also without a public origin
            let without_origin = site(&GENERATED);
            for (path, why) in [
                ("/articles/none", "given no language"),
                ("/articles/en-ja-en", "given en twice"),
                (
                    "/ar/articles/en-ja",
                    "not given ar, the language of this page",
                ),
                (
                    "/some/en-ar",
                    "given ar, and the page is not in ar (.only_in(…))",
                ),
            ] {
                for app in [&app, &without_origin] {
                    let (links, said) = rendered_at(app, path);
                    assert_eq!(links, [], "{path}");
                    assert!(
                        said.as_deref().is_some_and(|said| said.contains(why)),
                        "{path}: {said:?}"
                    );
                }
            }
            assert_eq!(
                rendered_at(&without_origin, "/articles/en-ja"),
                (Vec::new(), None)
            );
        }

        /// A page whose path without its language starts with a language's prefix (/{slug} at /ja/ja) has no path that
        /// `Lang::path` takes: the URL in the default language would be another page's (/ja, the Japanese top page)
        #[test]
        fn a_page_whose_path_starts_with_a_languages_prefix_names_no_language() {
            async fn slug(ctx: context::BundledPage<Lang>) -> crate::Result<Article> {
                match ctx.params().get("slug") {
                    Some("ar") => ctx.set_available_languages(&[ctx.locale()]),
                    _ => ctx.set_available_languages(&[Lang::En, Lang::Ja]),
                }
                Ok(Article {
                    said: String::new(),
                })
            }
            async fn both(ctx: context::BundledPage<Prefixed>) -> crate::Result<Article> {
                ctx.set_available_languages(Prefixed::ALL);
                Ok(Article {
                    said: String::new(),
                })
            }
            let app = __erase_app(
                App::new(&WITH_ORIGIN)
                    .locales::<Lang>()
                    .page(Page::at("/{slug}", slug).until_deploy())
                    .page(Page::at("/{slug}/{part}", slug).until_deploy()),
            );
            for path in ["/ja/ja", "/ja/ja/part"] {
                let (links, why) = rendered_at(&app, path);
                assert_eq!(links, [], "{path}");
                assert!(
                    why.as_deref().is_some_and(
                        |why| why.contains("already starts with the prefix of the language ja")
                    ),
                    "{path}: {why:?}"
                );
            }
            // One language alone has no other URL to be wrong about; a slug that only begins with the letters is no prefix
            assert_eq!(rendered_at(&app, "/ja/ar"), (Vec::new(), None));
            assert_eq!(
                rendered_at(&app, "/ja/jazz"),
                (
                    named(&[("en", "/jazz"), ("ja", "/ja/jazz"), ("x-default", "/jazz")]),
                    None
                )
            );
            // With a prefix on every language too, as Lang::path refuses it there
            let app = __erase_app(
                App::new(&WITH_ORIGIN)
                    .locales::<Prefixed>()
                    .page(Page::at("/{slug}", both).until_deploy()),
            );
            let (links, why) = rendered_at(&app, "/en/ja");
            assert_eq!(links, []);
            assert!(why.is_some_and(|why| why.contains("prefix of the language ja")));
        }

        /// The contexts of a page that reads no store can be sent and shared between threads, on a site with languages too
        #[test]
        fn the_contexts_of_a_bundled_page_are_send_and_sync() {
            fn check<T: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
            check::<context::BundledPage<Lang>>();
            check::<context::BundledMemberPage<Lang>>();
        }

        /// A generated page names the languages it was generated in, whatever its `load` says
        #[test]
        fn a_generated_page_does_not_take_its_languages_from_its_load() {
            async fn wrong(ctx: context::BundledPage<Lang>) -> crate::Result<Article> {
                ctx.set_available_languages(&[Lang::Ar]);
                Ok(Article {
                    said: String::new(),
                })
            }
            let out = out_dir("alternates-said");
            __erase_app(
                App::new(&WITH_ORIGIN).locales::<Lang>().page(
                    Page::at("/about", wrong)
                        .prerender()
                        .only_in([Lang::En, Lang::Ja]),
                ),
            )
            .write_prerendered_with(&out, None)
            .unwrap();
            assert_eq!(
                languages_named(&out, "ja/about.html"),
                named(&[
                    ("en", "/about"),
                    ("ja", "/ja/about"),
                    ("x-default", "/about")
                ])
            );
            let _ = std::fs::remove_dir_all(&out);
        }

        /// With a prefix on every language, each URL has its own, the default language's among them
        #[test]
        fn a_page_rendered_on_request_names_the_prefixed_urls() {
            async fn both(ctx: context::BundledPage<Prefixed>) -> crate::Result<Article> {
                ctx.set_available_languages(Prefixed::ALL);
                Ok(Article {
                    said: String::new(),
                })
            }
            let app = __erase_app(
                App::new(&WITH_ORIGIN)
                    .locales::<Prefixed>()
                    .page(Page::at("/", both).until_deploy())
                    .page(Page::at("/about", both).until_deploy()),
            );
            for (path, top) in [
                ("/en", ""),
                ("/ja", ""),
                ("/en/about", "/about"),
                ("/ja/about", "/about"),
            ] {
                let (en, ja) = (format!("/en{top}"), format!("/ja{top}"));
                assert_eq!(
                    rendered_at(&app, path),
                    (named(&[("en", &en), ("ja", &ja), ("x-default", &en)]), None),
                    "{path}"
                );
            }
        }

        #[cfg(feature = "markdown")]
        #[test]
        fn a_page_of_a_folder_of_markdown_names_the_languages_the_folder_has_it_in() {
            let dir = out_dir("alternates-markdown");
            for (file, text) in [
                ("en/index.md", "# Docs\n"),
                ("ja/index.md", "# ドキュメント\n"),
                ("en/next.md", "# Next\n"),
                ("ja/only.md", "# だけ\n"),
                ("ar/only.md", "# فقط\n"),
            ] {
                let file = dir.join("content").join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            let content: &'static str = Box::leak(
                dir.join("content")
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            );
            let app = __erase_app(App::new(&WITH_ORIGIN).locales::<Lang>().markdown(
                crate::Markdown::__folder(content, "content").at("/docs/"),
                |page: &crate::MarkdownPage<Lang>| Article {
                    said: page.title().to_string(),
                },
            ));
            let hooks = app
                .core
                .locales
                .expect("a site with languages has its hooks");
            let out = dir.join("out");
            crate::locale::in_site((hooks.default_locale)(), || {
                app.write_prerendered_with(&out, None)
            })
            .unwrap();
            for file in ["docs/index.html", "ja/docs/index.html"] {
                assert_eq!(
                    languages_named(&out, file),
                    named(&[
                        ("en", "/docs/"),
                        ("ja", "/ja/docs/"),
                        ("x-default", "/docs/")
                    ]),
                    "{file}"
                );
            }
            for file in ["ja/docs/only/index.html", "ar/docs/only/index.html"] {
                assert_eq!(
                    languages_named(&out, file),
                    named(&[("ja", "/ja/docs/only/"), ("ar", "/ar/docs/only/")]),
                    "{file}"
                );
            }
            assert_eq!(languages_named(&out, "docs/next/index.html"), []);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_url_of_a_list_in_a_language_the_page_is_not_in_stops_the_build() {
            let stopped_with = |app: App<Lang>| {
                let out = out_dir("refused");
                let why = __erase_app(app)
                    .write_prerendered_with(&out, None)
                    .unwrap_err();
                let _ = std::fs::remove_dir_all(&out);
                why
            };
            let why = stopped_with(
                App::new(&GENERATED).locales().page(
                    Page::at("/campaign", campaign)
                        .prerender_each(|| vec!["/ja/campaign".into(), "/campaign".into()])
                        .only_in([Lang::Ja]),
                ),
            );
            assert!(why.starts_with("/campaign: the page at /campaign lists this URL in .prerender_each(…), and the page is not in en (.only_in(…))"), "{why}");
            // Two URLs that write one file, after the languages are taken into account
            let why = stopped_with(
                App::new(&GENERATED).locales().page(
                    Page::at("/articles/{id}", article)
                        .prerender_each(|| vec!["/ja/articles/1".into(), "/ja/articles/1".into()]),
                ),
            );
            assert!(why.contains("\"/ja/articles/1\" is duplicated"), "{why}");
            // A URL whose path without the language is no URL of the page
            let why = stopped_with(App::new(&GENERATED).locales().page(
                Page::at("/articles/{id}", article).prerender_each(|| vec!["/ja/article/1".into()]),
            ));
            assert!(
                why.starts_with("/ja/article/1: the page at /articles/{id} lists this URL")
                    && why.contains("does not match the page's path"),
                "{why}"
            );
        }

        /// A page marked .unlocalized() is in no language, so a URL of its list at a language's path would hide that
        /// language's page there (Static Assets answers first). The route's declaration passes: only a value of its
        /// {param} is at the language's path
        #[test]
        fn a_url_of_a_page_in_no_language_at_a_language_path_stops_the_build() {
            let written = |app: App<Lang>| {
                let out = out_dir("unlocalized-at-a-language");
                let result = __erase_app(app).write_prerendered_with(&out, None);
                let _ = std::fs::remove_dir_all(&out);
                result
            };
            let page = |urls: fn() -> Vec<String>| {
                Page::at("/{section}/about", campaign)
                    .prerender_each(urls)
                    .unlocalized()
            };
            let site = |urls| {
                App::new(&GENERATED)
                    .locales()
                    .page(Page::at("/about", article).cache(Cache::None))
                    .page(page(urls))
            };
            let why = written(site(|| vec!["/ja/about".into()])).unwrap_err();
            assert_eq!(why, "/ja/about: the page at /{section}/about lists this URL in .prerender_each(…), and it is at /ja, the path of the language ja, though it is in no language: the generated file would be served before the pages in ja at that path. Take the URL out of the list, or change one of the paths");
            // Another first segment is written, at its path
            assert_eq!(written(site(|| vec!["/docs/about".into()])), Ok(1));
            // A URL written as a folder, and the folder of the language itself
            let why = written(site(|| vec!["/ja/about/".into()])).unwrap_err();
            assert!(why.starts_with("/ja/about/: the page at /{section}/about lists this URL in .prerender_each(…), and it is at /ja, the path of the language ja"), "{why}");
            let why = written(
                App::new(&GENERATED).locales().page(
                    Page::at("/{section}", campaign)
                        .prerender_each(|| vec!["/ja/".into()])
                        .unlocalized(),
                ),
            )
            .unwrap_err();
            assert!(
                why.starts_with("/ja/: the page at /{section} lists this URL")
                    && why.contains("the path of the language ja"),
                "{why}"
            );
            assert_eq!(written(site(|| vec!["/docs/about/".into()])), Ok(1));
            // A list with dates, as a list without
            let dated = |urls: crate::PrerenderDatedFn| {
                App::new(&GENERATED).locales().page(
                    Page::at("/{section}/about", campaign)
                        .prerender_each_dated(urls)
                        .unlocalized(),
                )
            };
            let why = written(dated(|| {
                vec![crate::PrerenderUrl::new("/ja/about").modified("2026-12-01")]
            }))
            .unwrap_err();
            assert_eq!(why, "/ja/about: the page at /{section}/about lists this URL in .prerender_each_dated(…), and it is at /ja, the path of the language ja, though it is in no language: the generated file would be served before the pages in ja at that path. Take the URL out of the list, or change one of the paths");
            let why = written(dated(|| vec![crate::PrerenderUrl::new("/ja/about/")])).unwrap_err();
            assert!(why.starts_with("/ja/about/: the page at /{section}/about lists this URL in .prerender_each_dated(…), and it is at /ja"), "{why}");
            assert_eq!(
                written(dated(|| vec![
                    crate::PrerenderUrl::new("/docs/about/").modified("2026-12-01")
                ])),
                Ok(1)
            );
            // With a prefix on every language, the default language's prefix too
            let out = out_dir("unlocalized-at-en");
            let why = __erase_app(
                App::new(&GENERATED).locales::<Prefixed>().page(
                    Page::at("/{section}/about", status)
                        .prerender_each(|| vec!["/en/about".into()])
                        .unlocalized(),
                ),
            )
            .write_prerendered_with(&out, None)
            .unwrap_err();
            let _ = std::fs::remove_dir_all(&out);
            assert!(
                why.starts_with("/en/about: the page at /{section}/about")
                    && why.contains("the path of the language en"),
                "{why}"
            );
            // A page at its path only, at the top of a language
            let why = written(
                App::new(&GENERATED).locales().page(
                    Page::at("/{section}", campaign)
                        .prerender_each(|| vec!["/ja".into()])
                        .unlocalized(),
                ),
            )
            .unwrap_err();
            assert!(
                why.starts_with("/ja: the page at /{section}")
                    && why.contains("the path of the language ja"),
                "{why}"
            );
        }

        /// A folder of Markdown on a site with languages (#381): a folder per language, each page at the URL of its
        /// language and written in it, with its URL in the other languages
        #[cfg(feature = "markdown")]
        #[test]
        fn a_folder_of_markdown_has_a_folder_per_language() {
            let dir = out_dir("markdown-per-language");
            for (file, text) in [
                ("en/index.md", "# Docs\n"),
                ("en/setup.md", "# Setup\n\n[Next](next.md)\n"),
                ("en/next.md", "# Next\n"),
                ("ja/index.md", "# ドキュメント\n"),
                ("ja/setup.md", "# 準備\n"),
                ("ja/next.md", "+++\ndraft = true\n+++\n# 次\n"),
            ] {
                let file = dir.join("content").join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            let content: &'static str = Box::leak(
                dir.join("content")
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            );
            let written = |at: &'static str, out: &str| {
                let app = __erase_app(App::new(&GENERATED).locales::<Lang>().markdown(
                    crate::Markdown::__folder(content, "content").at(at),
                    |page: &crate::MarkdownPage<Lang>| Article {
                        said: format!(
                            "{} {} {:?} {:?} {:?}",
                            page.locale().tag(),
                            page.title(),
                            page.url_in(Lang::En),
                            page.url_in(Lang::Ja),
                            page.url_in(Lang::Ar)
                        ),
                    },
                ));
                let hooks = app
                    .core
                    .locales
                    .expect("a site with languages has its hooks");
                let out = dir.join(out);
                crate::locale::in_site((hooks.default_locale)(), || {
                    app.write_prerendered_with(&out, Some(&out.join("record.bin")))
                })
            };
            assert_eq!(written("/docs/", "out"), Ok(5));
            let out = dir.join("out");
            assert_eq!(read(&out, "docs/index.html").trim_end(), "<html lang=\"en\" dir=\"ltr\"><head></head><body>en Docs Some(\"/docs/\") Some(\"/ja/docs/\") None</body></html>");
            assert_eq!(read(&out, "ja/docs/setup/index.html").trim_end(), "<html lang=\"ja\" dir=\"ltr\"><head></head><body>ja 準備 Some(\"/docs/setup/\") Some(\"/ja/docs/setup/\") None</body></html>");
            assert_eq!(read(&out, "docs/next/index.html").trim_end(), "<html lang=\"en\" dir=\"ltr\"><head></head><body>en Next Some(\"/docs/next/\") None None</body></html>");
            // A page a language has not is not written in it: its URL there is a 404
            assert!(!out.join("ja/docs/next/index.html").exists() && !out.join("ar").exists());
            // The default language has no prefix: no record, and a path under the folder is the default language's,
            // which is not looked up in a record
            assert!(!out.join("record.bin").exists());
            let app = __erase_app(App::new(&GENERATED).locales::<Lang>().markdown(
                crate::Markdown::__folder(content, "content").at("/docs/"),
                crate::markdown::page,
            ));
            crate::locale::set_record(None);
            assert!(matches!(
                resolved(&app, "/docs/none", Some("ja")),
                ResolvedGet::Unmatched
            ));
            // Per-language labels via .labels(|lang| match lang { ... }) with hermet::markdown::page
            static WITH_STYLE_CSP: crate::Generated = crate::Generated {
                head: "",
                csp: "default-src 'none'; style-src 'none'",
                form_redirects: &[],
                fixed_files: &[],
                public_origin: None,
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            };
            let app = __erase_app(
                App::new(&WITH_STYLE_CSP).locales::<Lang>().markdown(
                    crate::Markdown::__folder(content, "content")
                        .at("/docs/")
                        .labels(|lang| match lang {
                            Lang::En => crate::markdown::Labels::ENGLISH,
                            Lang::Ja => crate::markdown::Labels::new()
                                .nav("ページ一覧")
                                .pagination("前後のページ")
                                .previous("前へ")
                                .next("次へ"),
                            Lang::Ar => crate::markdown::Labels::new()
                                .nav("الصفحات")
                                .pagination("السابق والتالي")
                                .previous("السابق")
                                .next("التالي"),
                        }),
                    crate::markdown::page,
                ),
            );
            let hooks = app
                .core
                .locales
                .expect("a site with languages has its hooks");
            let out_labels = dir.join("out-labels");
            assert_eq!(
                crate::locale::in_site((hooks.default_locale)(), || app
                    .write_prerendered_with(&out_labels, None)),
                Ok(5)
            );
            let en_setup = read(&out_labels, "docs/setup/index.html");
            assert!(
                en_setup.contains("<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n"),
                "{en_setup}"
            );
            assert!(en_setup.contains("<nav class=\"md-pagination\" aria-label=\"Previous and next\">\n<a href=\"/docs/next/\" rel=\"prev\"><span>Previous</span> Next</a>\n</nav>"), "{en_setup}");
            let ja_setup = read(&out_labels, "ja/docs/setup/index.html");
            assert!(
                ja_setup.contains("<nav class=\"md-nav\" aria-label=\"ページ一覧\">\n<ul>\n"),
                "{ja_setup}"
            );
            assert!(ja_setup.contains("<nav class=\"md-pagination\" aria-label=\"前後のページ\">\n<a href=\"/ja/docs/\" rel=\"prev\"><span>前へ</span> ドキュメント</a>\n</nav>"), "{ja_setup}");
            assert!(
                ja_setup.contains(r##"<a class="md-skip-link" href="#md-content" lang="en">"##),
                "{ja_setup}"
            );
            assert_eq!(
                ja_setup.match_indices("lang=\"en\"").count(),
                1,
                "{ja_setup}"
            );
            // With a login flow whose `then` is a URL of a list, the record has that URL only, and no page of the folder
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_in_languages().then("/articles/2"))
                    .page(
                        Page::at("/articles/{id}", article)
                            .prerender_each(|| vec!["/ja/articles/2".into()]),
                    )
                    .markdown(
                        crate::Markdown::__folder(content, "content").at("/docs/"),
                        |page: &crate::MarkdownPage<Lang>| Article {
                            said: page.title().to_string(),
                        },
                    ),
            );
            let then = dir.join("out-then");
            assert_eq!(
                crate::locale::in_site(
                    (app.core
                        .locales
                        .expect("a site with languages has its hooks")
                        .default_locale)(),
                    || app.write_prerendered_with(&then, Some(&then.join("record.bin")))
                ),
                Ok(6)
            );
            let entries =
                hermet_syntax::langs_record::read(&std::fs::read(then.join("record.bin")).unwrap())
                    .unwrap()
                    .entries()
                    .map(|(path, mask)| (path.to_string(), mask))
                    .collect::<Vec<_>>();
            assert_eq!(entries, [("/articles/2".to_string(), 0b010)]);
            // Where a language's prefix is, for the folder's pages in the default language
            let why = written("/ja/", "out-ja").unwrap_err();
            assert!(why.starts_with("/ja/: a page of the Markdown of content (en/index.md), and it is at /ja, the path of the language ja"), "{why}");
            // The sitemap has each page in each language it is in, and no URL of a page missing in a language or a draft there
            static WITH_ORIGIN: crate::Generated = crate::Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: &[],
                public_origin: Some("https://example.com"),
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            };
            let app = __erase_app(App::new(&WITH_ORIGIN).locales::<Lang>().markdown(
                crate::Markdown::__folder(content, "content").at("/docs/"),
                |page: &crate::MarkdownPage<Lang>| Article {
                    said: page.title().to_string(),
                },
            ));
            let hooks = app
                .core
                .locales
                .expect("a site with languages has its hooks");
            let out = dir.join("out-sitemap");
            assert_eq!(
                crate::locale::in_site((hooks.default_locale)(), || app
                    .write_prerendered_with(&out, None)),
                Ok(5)
            );
            let sitemap = read(&out, "sitemap.xml");
            let listed: Vec<&str> = sitemap
                .split("<loc>")
                .skip(1)
                .map(|loc| loc.split("</loc>").next().unwrap())
                .collect();
            assert_eq!(
                listed,
                [
                    "https://example.com/docs/",
                    "https://example.com/docs/next/",
                    "https://example.com/docs/setup/",
                    "https://example.com/ja/docs/",
                    "https://example.com/ja/docs/setup/"
                ]
            );
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// The page of a folder of Markdown on a site with languages is in a language: {hermet:lang-field} writes it.
        /// On a site without languages it is in none, and the field stops the build
        #[cfg(feature = "markdown")]
        #[test]
        fn the_language_field_on_a_page_of_markdown_is_its_language() {
            let dir = out_dir("markdown-with-the-field");
            for file in ["ja/index.md", "en/index.md"] {
                std::fs::create_dir_all(dir.join("languages").join(file).parent().unwrap())
                    .unwrap();
                std::fs::write(dir.join("languages").join(file), "# Docs\n").unwrap();
            }
            std::fs::create_dir_all(dir.join("plain")).unwrap();
            std::fs::write(dir.join("plain/index.md"), "# Docs\n").unwrap();
            let folder = |name: &str| -> &'static str {
                Box::leak(
                    dir.join(name)
                        .to_string_lossy()
                        .into_owned()
                        .into_boxed_str(),
                )
            };
            let app = __erase_app(App::new(&GENERATED).locales::<Lang>().markdown(
                crate::Markdown::__folder(folder("languages"), "content").at("/docs/"),
                |_: &crate::MarkdownPage<Lang>| PlainPart {
                    part: Markup::of(&LangField),
                },
            ));
            let hooks = app
                .core
                .locales
                .expect("a site with languages has its hooks");
            assert_eq!(
                crate::locale::in_site((hooks.default_locale)(), || app
                    .write_prerendered_with(&dir.join("out"), None)),
                Ok(2)
            );
            assert_ne!(
                read(&dir.join("out"), "docs/index.html"),
                read(&dir.join("out"), "ja/docs/index.html")
            );
            assert!(read(&dir.join("out"), "ja/docs/index.html").contains("ja"));
            let app = __erase_app(App::new(&GENERATED).markdown(
                crate::Markdown::__folder(folder("plain"), "content").at("/docs/"),
                |_: &crate::MarkdownPage| PlainPart {
                    part: Markup::of(&LangField),
                },
            ));
            let why = app
                .write_prerendered_with(&dir.join("out-plain"), None)
                .unwrap_err();
            assert!(why.starts_with("/docs/: a page of the Markdown of content (index.md): a template writes {hermet:lang-field} where no page's language is known"), "{why}");
            assert!(!dir.join("out-plain/docs/index.html").exists());
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// On a site with a prefix on every language, the path without a language of a page of a folder of Markdown is
        /// redirected to a language the folder has it in, through the record; no other path is looked up in it
        #[cfg(feature = "markdown")]
        #[test]
        fn with_a_prefix_on_every_language_a_page_of_markdown_is_in_the_record() {
            let dir = out_dir("markdown-record");
            for (file, text) in [
                ("en/index.md", "# Docs\n"),
                ("en/setup.md", "# Setup\n"),
                ("ja/index.md", "# ドキュメント\n"),
                ("ja/only.md", "# 日本語だけ\n"),
                ("ja/setup.md", "+++\ndraft = true\n+++\n# 準備\n"),
            ] {
                let file = dir.join("content").join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            std::fs::create_dir_all(dir.join("empty")).unwrap();
            let folder = |name: &str| -> &'static str {
                Box::leak(
                    dir.join(name)
                        .to_string_lossy()
                        .into_owned()
                        .into_boxed_str(),
                )
            };
            let site = |name: &str| {
                __erase_app(
                    App::new(&GENERATED)
                        .locales::<Prefixed>()
                        .page(Page::at("/docs/about", status).prerender())
                        .markdown(
                            crate::Markdown::__folder(folder(name), "content").at("/docs/"),
                            |page: &crate::MarkdownPage<Prefixed>| Article {
                                said: page.title().to_string(),
                            },
                        ),
                )
            };
            let out = dir.join("out");
            let record = out.join("record.bin");
            assert_eq!(
                site("content").write_prerendered_with(&out, Some(&record)),
                Ok(6)
            );
            assert!(
                out.join("en/docs/setup/index.html").exists()
                    && out.join("ja/docs/only/index.html").exists()
            );
            // A draft is in no language: not generated, not in the record
            assert!(!out.join("ja/docs/setup").exists());
            let bytes = std::fs::read(&record).unwrap();
            let entries = hermet_syntax::langs_record::read(&bytes)
                .unwrap()
                .entries()
                .map(|(path, mask)| (path.to_string(), mask))
                .collect::<Vec<_>>();
            assert_eq!(
                entries,
                [
                    ("/docs/".to_string(), 0b11),
                    ("/docs/only/".to_string(), 0b10),
                    ("/docs/setup/".to_string(), 0b01)
                ]
            );
            // The Gate: a path without a language under the folder goes to a language that has the page
            let app = site("content");
            let routed = |path, accept| resolved(&app, path, accept);
            crate::locale::set_record(Some(bytes));
            assert!(
                matches!(routed("/docs", Some("ja")), ResolvedGet::Redirect(to) if to == "/ja/docs/")
            );
            assert!(
                matches!(routed("/docs", Some("en")), ResolvedGet::Redirect(to) if to == "/en/docs/")
            );
            assert!(
                matches!(routed("/docs/setup", Some("ja")), ResolvedGet::Redirect(to) if to == "/en/docs/setup/")
            );
            assert!(
                matches!(routed("/docs/only", None), ResolvedGet::Redirect(to) if to == "/ja/docs/only/")
            );
            assert!(matches!(
                routed("/docs/missing", Some("ja")),
                ResolvedGet::LocaleNotFound
            ));
            assert!(matches!(
                routed("/ja/docs/setup", None),
                ResolvedGet::LocaleNotFound
            ));
            // A route under the folder is the route's; a path outside the folder is not looked up, even without a record
            assert!(
                matches!(routed("/docs/about", Some("ja")), ResolvedGet::Redirect(url) if url == "/ja/docs/about")
            );
            crate::locale::set_record(None);
            assert!(matches!(routed("/docsx", None), ResolvedGet::Unmatched));
            assert!(matches!(routed("/other", None), ResolvedGet::Unmatched));
            assert!(matches!(
                routed("/docs/setup", None),
                ResolvedGet::Broken(_)
            ));
            // A route at the path of a page of the folder without its language answers that page's URLs: the build stops
            std::fs::write(dir.join("content/ja/about.md"), "# 概要\n").unwrap();
            let why = site("content")
                .write_prerendered_with(&dir.join("out-about"), None)
                .unwrap_err();
            assert!(why.starts_with("/ja/docs/about/: a page of the Markdown of content (ja/about.md), and the page at /docs/about answers it"), "{why}");
            std::fs::remove_file(dir.join("content/ja/about.md")).unwrap();
            // A translation written as a folder in each language (setup/index.md): one page in both languages
            for file in ["en/setup/index.md", "ja/setup/index.md"] {
                std::fs::create_dir_all(dir.join("nested").join(file).parent().unwrap()).unwrap();
                std::fs::write(dir.join("nested").join(file), "# Setup\n").unwrap();
            }
            let nested = dir.join("out-nested");
            assert_eq!(
                site("nested").write_prerendered_with(&nested, Some(&nested.join("record.bin"))),
                Ok(4)
            );
            let entries = hermet_syntax::langs_record::read(
                &std::fs::read(nested.join("record.bin")).unwrap(),
            )
            .unwrap()
            .entries()
            .map(|(path, mask)| (path.to_string(), mask))
            .collect::<Vec<_>>();
            assert_eq!(entries, [("/docs/setup/".to_string(), 0b11)]);
            // A folder without a page still has its record: a path under it is then a 404
            let empty = dir.join("out-empty");
            assert_eq!(
                site("empty").write_prerendered_with(&empty, Some(&empty.join("record.bin"))),
                Ok(2)
            );
            assert!(hermet_syntax::langs_record::read(
                &std::fs::read(empty.join("record.bin")).unwrap()
            )
            .unwrap()
            .is_empty());
            let _ = std::fs::remove_dir_all(&dir);
        }

        async fn post(ctx: context::BundledPage<Prefixed>) -> crate::Result<Article> {
            Ok(Article {
                said: format!("{} {}", ctx.locale().tag(), ctx.url().as_str()),
            })
        }

        /// With a prefix on every language, the languages each URL of a list was written in go to the record, for the
        /// redirect of the path without a language. Only the pages of a list: a page at its own path is in all its languages
        #[test]
        fn with_a_prefix_on_every_language_the_record_holds_the_languages_of_each_url_of_a_list() {
            let out = out_dir("record");
            let record = out.join("record.bin");
            let site = || {
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .page(Page::at("/", post).prerender())
                    .page(Page::at("/posts/{slug}", post).prerender_each(|| {
                        vec![
                            "/en/posts/a".into(),
                            "/ja/posts/a".into(),
                            "/en/posts/b".into(),
                            "/ja/posts/c/".into(),
                        ]
                    }))
                    .page(Page::at("/status", status).prerender().unlocalized())
            };
            assert_eq!(
                __erase_app(site()).write_prerendered_with(&out, Some(&record)),
                Ok(7)
            );
            assert!(
                read(&out, "en.html").contains("<body>en /en</body>")
                    && read(&out, "ja.html").contains("<body>ja /ja</body>")
            );
            assert!(read(&out, "ja/posts/c/index.html").contains("<body>ja /ja/posts/c/</body>"));
            assert!(
                read(&out, "status.html").contains("<body>en /status</body>"),
                "one page, at its path"
            );
            let bytes = std::fs::read(&record).unwrap();
            let read = hermet_syntax::langs_record::read(&bytes).unwrap();
            assert_eq!(read.languages(), 2);
            assert_eq!(
                read.entries().collect::<Vec<_>>(),
                [("/posts/a", 0b11), ("/posts/b", 0b01), ("/posts/c/", 0b10)]
            );
            // The same pages write the same record
            let again = out_dir("record-again");
            __erase_app(site())
                .write_prerendered_with(&again, Some(&again.join("record.bin")))
                .unwrap();
            assert_eq!(std::fs::read(again.join("record.bin")).unwrap(), bytes);
            // A URL that names no language, on a site where every language has a prefix
            let none = out_dir("record-none");
            let why =
                __erase_app(App::new(&GENERATED).locales::<Prefixed>().page(
                    Page::at("/posts/{slug}", post).prerender_each(|| vec!["/posts/a".into()]),
                ))
                .write_prerendered_with(&none, None)
                .unwrap_err();
            assert!(why.starts_with("/posts/a: the page at /posts/{slug} lists this URL in .prerender_each(…), and it names no language, and every language of the site has a prefix"), "{why}");
            // A list that writes nothing still has its record: a path without a language is then a 404
            let empty = out_dir("record-empty");
            assert_eq!(
                __erase_app(
                    App::new(&GENERATED)
                        .locales::<Prefixed>()
                        .page(Page::at("/posts/{slug}", post).prerender_each(Vec::new))
                )
                .write_prerendered_with(&empty, Some(&empty.join("record.bin"))),
                Ok(0)
            );
            assert!(hermet_syntax::langs_record::read(
                &std::fs::read(empty.join("record.bin")).unwrap()
            )
            .unwrap()
            .is_empty());
            // No page of a list: no record, also when static generation names the file
            let without = out_dir("record-without");
            assert_eq!(
                __erase_app(
                    App::new(&GENERATED)
                        .locales::<Prefixed>()
                        .page(Page::at("/", post).prerender())
                )
                .write_prerendered_with(&without, Some(&without.join("record.bin"))),
                Ok(2)
            );
            assert!(!without.join("record.bin").exists());
            for dir in [out, again, none, empty, without] {
                let _ = std::fs::remove_dir_all(dir);
            }
        }

        /// On a site whose default language has no prefix, the record has only the URLs of the login flows' `then`
        /// that are in a list: the browser is sent to a language the URL was written in
        #[test]
        fn without_a_prefix_on_the_default_language_the_record_holds_only_the_urls_of_then() {
            let out = out_dir("record-then");
            let record = out.join("record.bin");
            let site = |then: &'static str| {
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .email_login(login_in_languages().then(then))
                    .page(Page::at("/articles/{id}", article).prerender_each(|| {
                        vec![
                            "/ja/articles/1".into(),
                            "/articles/2".into(),
                            "/ja/articles/2/".into(),
                        ]
                    }))
                    .page(
                        Page::at("/posts/{slug}", article)
                            .prerender_each(|| vec!["/posts/a".into()]),
                    )
            };
            assert_eq!(
                __erase_app(site("/articles/2?from=login"))
                    .write_prerendered_with(&out, Some(&record)),
                Ok(4)
            );
            let read = hermet_syntax::langs_record::read(&std::fs::read(&record).unwrap())
                .unwrap()
                .entries()
                .map(|(path, mask)| (path.to_string(), mask))
                .collect::<Vec<_>>();
            assert_eq!(
                read,
                [
                    ("/articles/2".to_string(), 0b001),
                    ("/articles/2/".to_string(), 0b010)
                ]
            );
            // `then` at a page that is not in a list: no record
            let without = out_dir("record-then-without");
            assert_eq!(
                __erase_app(site("/account"))
                    .write_prerendered_with(&without, Some(&without.join("record.bin"))),
                Ok(4)
            );
            assert!(!without.join("record.bin").exists());
            for dir in [out, without] {
                let _ = std::fs::remove_dir_all(dir);
            }
        }

        #[test]
        fn a_page_at_its_path_only_reads_the_default_language_there() {
            // A load that reads the language, on a page marked .unlocalized(), on a site with a prefix on every language
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .page(Page::at("/status", status).until_deploy().unlocalized()),
            );
            assert!(
                matches!(resolved(&app, "/status", None), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "en")
            );
            // At no language's path, the default language's included: only /status reaches the Shared Renderer, so the page
            // has one cache entry
            for other in ["/en/status", "/ja/status"] {
                assert!(
                    matches!(resolved(&app, other, None), ResolvedGet::LocaleNotFound),
                    "{other}"
                );
            }
            let (page, params, locale) = match resolve_get(&app, "/status", None).unwrap() {
                ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                    (page, params, locale)
                }
                _ => panic!("the status page is a page"),
            };
            let load_in = app
                .core
                .load_in
                .expect("a site with languages calls a load in its language");
            let html = rendered(crate::prerender::finished(load_in(
                locale,
                "/status",
                &Default::default(),
                &page.body.load,
                Shared {
                    env: None,
                    names: Default::default(),
                },
                params,
                None,
            )));
            // ctx.locale() is the default language, ctx.url() the path itself, and <html lang> the default language.
            // No other language's URL is written (no hreflang)
            assert_eq!(
                html,
                "<html lang=\"en\" dir=\"ltr\"><head></head><body>en /status</body></html>"
            );
            assert!(crate::locale::rendering_is_empty());
        }

        /// What an Island returns
        struct Bit;
        impl crate::Islands for Bit {}
        impl crate::EmbeddableTemplate for Bit {}
        impl crate::Template for Bit {
            fn __hermet_render(&self, _out: &mut String) {}
        }
        async fn cart(ctx: context::ServerIsland<Lang>) -> crate::Result<Bit> {
            let _: Lang = ctx.locale();
            Ok(Bit)
        }
        async fn sorted(ctx: context::ServerIslandWithQuery<Lang>) -> crate::Result<Option<Bit>> {
            let _: (Lang, &crate::Query) = (ctx.locale(), ctx.query());
            Ok(None)
        }
        async fn anyone(_ctx: context::ServerIsland) -> crate::Result<Bit> {
            Ok(Bit)
        }
        async fn prefixed(_ctx: context::ServerIsland<Prefixed>) -> crate::Result<Bit> {
            Ok(Bit)
        }
        /// Another type of the same name as the site's
        mod same_name {
            use crate::locale::{Dir, Prefix};
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(super) enum Lang {
                En,
            }
            impl crate::Locale for Lang {
                const ALL: &'static [Self] = &[Lang::En];
                const DEFAULT: Self = Lang::En;
                fn tag(self) -> &'static str {
                    "en"
                }
                fn prefix(self) -> Option<Prefix> {
                    None
                }
                fn dir(self) -> Dir {
                    Dir::Ltr
                }
            }
        }
        async fn same_name_island(
            _ctx: context::ServerIsland<same_name::Lang>,
        ) -> crate::Result<Bit> {
            Ok(Bit)
        }

        /// A document whose template wires the Islands `I` (one placeholder, "cart")
        struct Wired<I>(std::marker::PhantomData<I>);
        trait WireOne: 'static {
            fn wire<K: IslandWiring>(islands: &mut IslandRegistry<K>);
        }
        impl<I: WireOne> crate::Islands for Wired<I> {
            const PLACEHOLDER_NAMES: &'static [&'static str] = &["cart"];
            fn wire<K: IslandWiring>(islands: &mut IslandRegistry<K>) {
                I::wire(islands)
            }
        }
        impl<I: WireOne> crate::DocumentTemplate for Wired<I> {}
        impl<I: WireOne> crate::Template for Wired<I> {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str(
                    "<html><head></head><body><div data-island=\"cart\"></div></body></html>",
                );
            }
        }
        macro_rules! wires {
            ($name:ident, $($add:tt)*) => {
                struct $name;
                impl WireOne for $name {
                    fn wire<K: IslandWiring>(islands: &mut IslandRegistry<K>) {
                        islands.$($add)*;
                    }
                }
            };
        }
        wires!(CartOfLang, add("cart", cart));
        wires!(SortedOfLang, add_with_query("cart", &["sort"], sorted));
        wires!(CartOfAnyone, add("cart", anyone));
        wires!(CartOfPrefixed, add("cart", prefixed));
        wires!(CartOfSameName, add("cart", same_name_island));
        async fn fragment() -> crate::Result<Bit> {
            Ok(Bit)
        }
        fn load<I: WireOne>(
        ) -> impl Fn() -> std::pin::Pin<Box<dyn Future<Output = crate::Result<Wired<I>>>>> {
            || Box::pin(async { Ok(Wired(std::marker::PhantomData)) })
        }

        /// `{hermet:lang-field}` alone: a part a load, an Island or a form renders itself
        struct LangField;
        impl crate::Islands for LangField {}
        impl crate::EmbeddableTemplate for LangField {}
        impl crate::Template for LangField {
            fn __hermet_render(&self, out: &mut String) {
                crate::locale::__lang_field(out);
            }
        }
        /// A document with `{hermet:lang}` and a part rendered before it (`Markup::of`)
        struct WithPart {
            part: Markup,
        }
        impl crate::Islands for WithPart {
            const PAGE_LANGUAGE: u8 = hermet_syntax::PAGE_LANGUAGE_PLACEHOLDER;
        }
        impl crate::DocumentTemplate for WithPart {}
        impl crate::Template for WithPart {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<html lang=\"");
                out.push_str(crate::locale::__page_lang());
                out.push_str("\"><head></head><body>");
                crate::TextValue::write_text(&self.part, out);
                out.push_str("</body></html>");
            }
        }
        /// A load that renders a part itself, as `Markup::of` does, outside the template's rendering
        async fn with_part(ctx: context::BundledPage<Lang>) -> crate::Result<WithPart> {
            let _: Lang = ctx.locale();
            Ok(WithPart {
                part: Markup::of(&LangField),
            })
        }
        fn field_of(tag: &str) -> String {
            format!("<input type=\"hidden\" name=\"hermet-lang\" value=\"{tag}\">")
        }
        /// A document whose template writes `{hermet:lang-field}`, and no language on `<html>`
        struct FormAlone;
        impl crate::Islands for FormAlone {
            const PAGE_LANGUAGE: u8 = hermet_syntax::PAGE_LANG_FIELD;
        }
        impl crate::DocumentTemplate for FormAlone {}
        impl crate::Template for FormAlone {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<html><head></head><body><form method=\"post\">");
                crate::locale::__lang_field(out);
                out.push_str("</form></body></html>");
            }
        }
        async fn form_alone(_ctx: context::BundledPage) -> crate::Result<FormAlone> {
            Ok(FormAlone)
        }
        /// A document that writes no language, with a part rendered before it
        struct PlainPart {
            part: Markup,
        }
        impl crate::Islands for PlainPart {}
        impl crate::DocumentTemplate for PlainPart {}
        impl crate::Template for PlainPart {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<html><head></head><body>");
                crate::TextValue::write_text(&self.part, out);
                out.push_str("</body></html>");
            }
        }
        async fn plain_part(_ctx: context::BundledPage) -> crate::Result<PlainPart> {
            Ok(PlainPart {
                part: Markup::of(&LangField),
            })
        }

        #[test]
        fn a_site_without_languages_refuses_a_page_that_writes_the_field_and_a_generated_page_with_one(
        ) {
            // The page's template: refused when the manifest is complete, as {hermet:lang} is
            let refused = stopped(|| {
                let _ = __erase_app(
                    App::new(&GENERATED).page(Page::at("/contact", form_alone).until_deploy()),
                );
            });
            assert!(
                refused.contains(
                    "page /contact writes {hermet:lang-field}, and the site declares no languages"
                ),
                "{refused}"
            );
            let _ = __erase_app(
                App::new(&GENERATED)
                    .page(Page::at("/contact", form_alone).until_deploy())
                    .locales::<Lang>(),
            );
            // A part its load renders is not seen by the manifest: static generation stops at that page, and writes nothing
            let out = out_dir("misplaced");
            let generated = __erase_app(
                App::new(&GENERATED).page(Page::at("/contact", plain_part).prerender()),
            );
            let Err(why) = generated.write_prerendered_with(&out, None) else {
                panic!("static generation stops")
            };
            assert!(why.starts_with("/contact: the page at /contact: a template writes {hermet:lang-field} where no page's language is known"), "{why}");
            assert!(!out.join("contact.html").exists());
            let _ = std::fs::remove_dir_all(out);
            // The same page on a site with languages is written in each language
            let out = out_dir("placed");
            let generated = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(Page::at("/contact", plain_part).prerender()),
            );
            assert_eq!(generated.write_prerendered_with(&out, None), Ok(3));
            assert!(read(&out, "ja/contact.html").contains(&field_of("ja")));
            let _ = std::fs::remove_dir_all(out);
        }

        /// `App::routes` on a site with languages (#317): the language type is the site's, written once, and the
        /// closures of the four kinds read the language of the page without naming it.
        #[test]
        fn a_closure_page_reads_the_language_of_the_site_from_its_routes() {
            const REGULAR: Member = Member::new("regular");
            let site = App::new(&GENERATED).locales::<Lang>();
            let routes = site.routes();
            let site = site
                .page(
                    Page::at(routes.shared("/shared"), |ctx| async move {
                        let _ = ctx.shared();
                        Ok(Article {
                            said: format!("shared {} {}", ctx.locale().tag(), ctx.url().as_str()),
                        })
                    })
                    .cache(Cache::Ttl(60)),
                )
                .page(
                    Page::at(routes.bundled("/bundled"), |ctx| async move {
                        Ok(Article {
                            said: format!("bundled {} {}", ctx.locale().tag(), ctx.url().as_str()),
                        })
                    })
                    .until_deploy(),
                )
                .page(
                    Page::at(routes.per_member("/member"), |ctx| async move {
                        let _ = ctx.shared();
                        Ok(Article {
                            said: format!(
                                "{} {} {}",
                                ctx.member().name(),
                                ctx.locale().tag(),
                                ctx.url().as_str()
                            ),
                        })
                    })
                    .only_for([REGULAR])
                    .cache(Cache::None),
                )
                .page(
                    Page::at(
                        routes.per_member_bundled("/bundled-member"),
                        |ctx| async move {
                            Ok(Article {
                                said: format!(
                                    "{} {} {}",
                                    ctx.member().name(),
                                    ctx.locale().tag(),
                                    ctx.url().as_str()
                                ),
                            })
                        },
                    )
                    .only_for([REGULAR])
                    .until_deploy(),
                )
                // A closure that reads no language, a page in some of the languages, and one at its path only
                .page(
                    Page::at(routes.shared("/plain"), |ctx| async move {
                        let _ = ctx.shared();
                        Ok(Article {
                            said: "plain".to_string(),
                        })
                    })
                    .cache(Cache::None),
                )
                .page(
                    Page::at(routes.bundled("/some"), |ctx| async move {
                        Ok(Article {
                            said: ctx.locale().tag().to_string(),
                        })
                    })
                    .until_deploy()
                    .only_in([Lang::Ja]),
                )
                .page(
                    Page::at(routes.bundled("/alone"), |ctx| async move {
                        Ok(Article {
                            said: ctx.locale().tag().to_string(),
                        })
                    })
                    .until_deploy()
                    .unlocalized(),
                );
            let app = __erase_app(site);
            let load_in = app
                .core
                .load_in
                .expect("a site with languages calls a load in its language");
            for (path, member, said) in [
                ("/shared", None, "shared en /shared"),
                ("/ja/shared", None, "shared ja /ja/shared"),
                ("/ar/bundled", None, "bundled ar /ar/bundled"),
                ("/ja/member", Some(REGULAR), "regular ja /ja/member"),
                (
                    "/bundled-member",
                    Some(REGULAR),
                    "regular en /bundled-member",
                ),
                ("/ja/plain", None, "plain"),
                ("/ja/some", None, "ja"),
                ("/alone", None, "en"),
            ] {
                let (page, params, locale) = match resolve_get(&app, path, None).unwrap() {
                    ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                        (page, params, locale)
                    }
                    _ => panic!("{path} is a page"),
                };
                let html = rendered(crate::prerender::finished(load_in(
                    locale,
                    path,
                    &Default::default(),
                    &page.body.load,
                    Shared {
                        env: None,
                        names: Default::default(),
                    },
                    params,
                    member,
                )));
                assert!(
                    html.contains(&format!("<body>{said}</body>")),
                    "{path}: {html}"
                );
            }
            // Generated at build time, one page per language
            let site = App::new(&GENERATED).locales::<Lang>();
            let routes = site.routes();
            let out = out_dir("routes");
            let app = __erase_app(
                site.page(
                    Page::at(routes.bundled("/hello"), |ctx| async move {
                        Ok(Article {
                            said: ctx.locale().tag().to_string(),
                        })
                    })
                    .prerender(),
                ),
            );
            assert_eq!(app.write_prerendered_with(&out, None), Ok(3));
            assert!(
                read(&out, "ja/hello.html").contains("<body>ja")
                    && read(&out, "ar/hello.html").contains("<body>ar")
            );
            let _ = std::fs::remove_dir_all(out);
        }

        #[test]
        fn what_a_load_renders_itself_is_in_the_pages_language() {
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(Page::at("/contact", with_part).until_deploy()),
            );
            let load_in = app
                .core
                .load_in
                .expect("a site with languages calls a load in its language");
            for (path, tag) in [
                ("/contact", "en"),
                ("/ja/contact", "ja"),
                ("/ar/contact", "ar"),
            ] {
                let (page, params, locale) = match resolve_get(&app, path, None).unwrap() {
                    ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                        (page, params, locale)
                    }
                    _ => panic!("the contact page is a page"),
                };
                let html = rendered(crate::prerender::finished(load_in(
                    locale,
                    path,
                    &Default::default(),
                    &page.body.load,
                    Shared {
                        env: None,
                        names: Default::default(),
                    },
                    params,
                    None,
                )));
                assert_eq!(
                    html,
                    format!(
                        "<html lang=\"{tag}\"><head></head><body>{}</body></html>",
                        field_of(tag)
                    ),
                    "{path}"
                );
                assert!(
                    crate::locale::rendering_is_empty(),
                    "nothing is left set after the load"
                );
            }
            // Generated at build time: the load is polled in the language of each URL
            let out = out_dir("part");
            let generated = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(Page::at("/contact", with_part).prerender()),
            );
            assert_eq!(generated.write_prerendered_with(&out, None), Ok(3));
            assert!(read(&out, "ja/contact.html").contains(&field_of("ja")));
            assert!(read(&out, "ar/contact.html").contains(&field_of("ar")));
            assert!(read(&out, "contact.html").contains(&field_of("en")));
            let _ = std::fs::remove_dir_all(out);
        }

        #[test]
        fn a_form_with_languages_takes_one_language_of_the_site_and_refuses_the_rest() {
            let read = |body: &str| {
                form_language::<Lang>(FormData::parse(body))
                    .map(|(locale, form)| (locale, form.pairs().to_vec()))
            };
            let name = || vec![("name".to_string(), "Aki".to_string())];
            assert_eq!(
                read("hermet-lang=ja&name=Aki"),
                Some((Lang::Ja, name())),
                "the field is taken out of the values"
            );
            assert_eq!(read("name=Aki&hermet-lang=ar"), Some((Lang::Ar, name())));
            assert_eq!(read("hermet-lang=en"), Some((Lang::En, Vec::new())));
            // Refused (400), without calling the handler
            for body in [
                "name=Aki",                               // missing
                "hermet-lang=&name=Aki",                  // empty
                "hermet-lang",                            // empty, without =
                "hermet-lang=ja&hermet-lang=ja",          // twice, the same
                "hermet-lang=ja&name=Aki&hermet-lang=en", // twice, two languages
                "hermet-lang=fr",                         // not a language of the site
                "hermet-lang=JA",                         // not as Hermet writes it
                "hermet-lang=ja-JP",
                "hermet-lang=%2Fja", // a URL's prefix
                "hermet-lang=%20ja",
                "hermet-lang=ja&name=%zz", // a body that cannot be read
                "Hermet-Lang=ja",          // another field's name
            ] {
                assert_eq!(read(body), None, "{body}");
            }
            // A form whose handler takes context::Form reads no language: its values are as they were sent
            assert_eq!(
                FormData::parse("hermet-lang=JA&name=Aki")
                    .unwrap()
                    .get("hermet-lang"),
                Some("JA")
            );
        }

        /// A future that is pending once, as an await of a binding is
        struct YieldOnce(bool);
        impl Future for YieldOnce {
            type Output = ();
            fn poll(
                mut self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<()> {
                if std::mem::replace(&mut self.0, true) {
                    return std::task::Poll::Ready(());
                }
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }

        #[test]
        fn a_forms_handler_writes_the_forms_language_when_it_is_called_and_after_an_await() {
            // An English-default site, a form sent in Japanese, and another language set around the handler
            let en = crate::locale::locale_index(Lang::En);
            let field = || Markup::of(&LangField).into_html();
            crate::locale::render_in(Some(en), || {
                // A closure that renders before it returns its future, and its future renders after an await
                let mut work = in_form_language::<Lang, (String, String)>(
                    FormData::parse("name=Aki&hermet-lang=ja"),
                    |locale, form| {
                        assert_eq!((locale, form.get("hermet-lang")), (Lang::Ja, None));
                        let before = field();
                        Box::pin(async move {
                            YieldOnce(false).await;
                            (before, field())
                        })
                    },
                )
                .expect("a language of the site");
                assert_eq!(
                    crate::locale::rendering(),
                    Some(en),
                    "put back once the future is made"
                );
                let waker = std::task::Waker::noop();
                let mut cx = std::task::Context::from_waker(waker);
                assert!(work.as_mut().poll(&mut cx).is_pending());
                assert_eq!(
                    crate::locale::rendering(),
                    Some(en),
                    "put back between polls"
                );
                let std::task::Poll::Ready((before, after)) = work.as_mut().poll(&mut cx) else {
                    panic!("ready after one await")
                };
                assert_eq!((before, after), (field_of("ja"), field_of("ja")));
                assert_eq!(
                    crate::locale::rendering(),
                    Some(en),
                    "put back after the handler"
                );
            });
            assert!(crate::locale::rendering_is_empty());
            // A form that is refused (400) calls nothing
            assert!(in_form_language::<Lang, ()>(
                FormData::parse("hermet-lang=fr"),
                |_, _| panic!("not called")
            )
            .is_none());
        }

        #[test]
        fn an_islands_view_made_before_its_future_is_in_the_pages_language() {
            // Both Gate paths make an Island's work with island_in: a page's Islands, and those of a page a form shows
            let ja = crate::locale::locale_index(Lang::Ja);
            let field = || Markup::of(&LangField).into_html();
            let island = |lang| {
                crate::locale::island_in(lang, move || -> Boxed<Result<Option<String>>> {
                    let before = field();
                    Box::pin(async move {
                        YieldOnce(false).await;
                        Ok(Some(format!("{before}|{}", field())))
                    })
                })
            };
            let waker = std::task::Waker::noop();
            let mut cx = std::task::Context::from_waker(waker);
            let mut work = island(Some(ja));
            assert!(crate::locale::rendering_is_empty());
            assert!(work.as_mut().poll(&mut cx).is_pending());
            let std::task::Poll::Ready(Ok(Some(written))) = work.as_mut().poll(&mut cx) else {
                panic!("ready after one await")
            };
            assert_eq!(written, format!("{}|{}", field_of("ja"), field_of("ja")));
            assert!(crate::locale::rendering_is_empty());
            // In no language (a page a form without the language shows again): the field is written as nothing, and the
            // Island fails, as one that returns an error does (logged; its placeholder is kept)
            let mut work = island(None);
            assert!(work.as_mut().poll(&mut cx).is_pending());
            let std::task::Poll::Ready(Err(e)) = work.as_mut().poll(&mut cx) else {
                panic!("the Island fails")
            };
            assert!(e.to_string().contains("{hermet:lang-field}"), "{e}");
        }

        #[test]
        fn the_page_a_form_shows_again_is_in_the_forms_language() {
            // The handler's work runs in the form's language (context::Form<Lang>): what it renders itself is in it, and
            // so is the page it shows, and its Islands
            let ja = crate::locale::locale_index(Lang::Ja);
            let work: std::pin::Pin<Box<dyn Future<Output = InvalidPage>>> = Box::pin(async {
                InvalidPage::of_in(
                    Lang::Ja,
                    &WithPart {
                        part: Markup::of(&LangField),
                    },
                )
            });
            let page = crate::prerender::finished(crate::locale::in_language(Some(ja), work))
                .expect("ready");
            assert_eq!(
                page.html,
                format!(
                    "<html lang=\"ja\"><head></head><body>{}</body></html>",
                    field_of("ja")
                )
            );
            assert_eq!(page.language, Some(ja), "its Islands run in it");
            assert!(page.other_language.is_none());
            // Written in the language given, also outside the work's language
            let ar = InvalidPage::of_in(
                Lang::Ar,
                &Article {
                    said: "refused".into(),
                },
            );
            assert!(
                ar.html.starts_with("<html lang=\"ar\" dir=\"rtl\">"),
                "{}",
                ar.html
            );
            assert!(crate::locale::rendering_is_empty());
            // InvalidPage::of, in such a handler, keeps the language its document was written in for its Islands
            let work: std::pin::Pin<Box<dyn Future<Output = InvalidPage>>> = Box::pin(async {
                InvalidPage::of(&Wired::<CartOfAnyone>(std::marker::PhantomData))
            });
            assert_eq!(
                crate::prerender::finished(crate::locale::in_language(Some(ja), work))
                    .expect("ready")
                    .language,
                Some(ja)
            );
            assert_eq!(
                InvalidPage::of(&Wired::<CartOfAnyone>(std::marker::PhantomData)).language,
                None,
                "a handler that takes no language"
            );
            // In a layout too
            let laid =
                InvalidPage::in_layout_in(Lang::Ja, LangField, |main: PageMain<LangField>| {
                    WithPart {
                        part: main.into_markup().0,
                    }
                });
            assert!(laid.html.contains(&field_of("ja")), "{}", laid.html);
        }

        #[test]
        fn an_island_of_another_language_type_stops_the_page_a_form_shows_before_it_runs() {
            let shown = |page: InvalidPage| (page.islands.len(), page.other_language);
            // The form's language type, or none: run in the form's language
            assert_eq!(
                shown(InvalidPage::of_in(
                    Lang::Ja,
                    &Wired::<CartOfLang>(std::marker::PhantomData)
                )),
                (1, None)
            );
            assert_eq!(
                shown(InvalidPage::of_in(
                    Lang::Ja,
                    &Wired::<SortedOfLang>(std::marker::PhantomData)
                )),
                (1, None)
            );
            assert_eq!(
                shown(InvalidPage::of_in(
                    Lang::Ja,
                    &Wired::<CartOfAnyone>(std::marker::PhantomData)
                )),
                (1, None)
            );
            // Another type, and another type of the same name: compared by TypeId, whatever the derive or a hand-written impl
            for (refused, type_name) in [
                (
                    shown(InvalidPage::of_in(
                        Lang::Ja,
                        &Wired::<CartOfPrefixed>(std::marker::PhantomData),
                    )),
                    std::any::type_name::<Prefixed>(),
                ),
                (
                    shown(InvalidPage::of_in(
                        Lang::Ja,
                        &Wired::<CartOfSameName>(std::marker::PhantomData),
                    )),
                    std::any::type_name::<same_name::Lang>(),
                ),
            ] {
                let why = refused.1.expect("refused");
                assert!(why.starts_with(&format!("the Server Island \"cart\" takes the language type {type_name}, and the form's is {}", std::any::type_name::<Lang>())), "{why}");
            }
        }

        #[test]
        fn an_island_receives_the_language_of_its_page() {
            let app = __erase_app(app());
            let of = |path| <Lang as SiteLocale>::current(island_lang(&app, path));
            assert_eq!(
                (
                    of("/articles/1"),
                    of("/ja/articles/1"),
                    of("/ar/articles/1"),
                    of("/ja/campaign")
                ),
                (Lang::En, Lang::Ja, Lang::Ar, Lang::Ja)
            );
            // A page marked .unlocalized(): the default language, on a site with a prefix on every language too
            assert_eq!(of("/status"), Lang::En);
            let prefixed = __erase_app(
                App::new(&GENERATED)
                    .locales::<Prefixed>()
                    .page(Page::at("/status", status).until_deploy().unlocalized()),
            );
            assert_eq!(
                <Prefixed as SiteLocale>::current(island_lang(&prefixed, "/status")),
                Prefixed::En
            );
            assert_eq!(
                <Prefixed as SiteLocale>::current(island_lang(&prefixed, "/ja/status")),
                Prefixed::En,
                "a 404, which runs no Island"
            );
        }

        #[test]
        fn an_island_of_the_site_language_type_is_on_its_pages() {
            // On a page, in the layout, with the query, on a page marked .unlocalized(), and on a page added before the
            // languages are declared (checked when the manifest is complete)
            let _ = __erase_app(
                App::new(&GENERATED)
                    .page(Page::at("/before", load::<CartOfLang>()).until_deploy())
                    .locales::<Lang>()
                    .page(Page::at("/cart", load::<CartOfLang>()).until_deploy())
                    .page(Page::at("/sorted", load::<SortedOfLang>()).until_deploy())
                    .page(Page::at("/anyone", load::<CartOfAnyone>()).until_deploy())
                    .page(
                        Page::at("/framed", fragment)
                            .layout(|_main: crate::PageMain<Bit>| {
                                Wired::<CartOfLang>(std::marker::PhantomData)
                            })
                            .until_deploy(),
                    )
                    .page(
                        Page::at("/one", load::<CartOfLang>())
                            .until_deploy()
                            .unlocalized(),
                    ),
            );
            // An Island that takes no language is on a site without languages
            let _ = __erase_app(
                App::new(&GENERATED)
                    .page(Page::at("/anyone", load::<CartOfAnyone>()).until_deploy()),
            );
        }

        #[test]
        fn an_island_of_another_language_type_stops_the_manifest() {
            let other = stopped(|| {
                let _ = __erase_app(
                    App::new(&GENERATED)
                        .locales::<Lang>()
                        .page(Page::at("/cart", load::<CartOfPrefixed>()).until_deploy()),
                );
            });
            assert!(
                other.contains("page /cart: the Server Island \"cart\" takes the language type")
                    && other.contains("Prefixed, and the site's is"),
                "{other}"
            );
            // A type of the same name is another type
            let same_name = stopped(|| {
                let _ = __erase_app(
                    App::new(&GENERATED)
                        .locales::<Lang>()
                        .page(Page::at("/cart", load::<CartOfSameName>()).until_deploy()),
                );
            });
            assert!(
                same_name.contains("same_name::Lang, and the site's is"),
                "{same_name}"
            );
            // In the layout, and on a page added before the languages
            let framed = stopped(|| {
                let _ = __erase_app(
                    App::new(&GENERATED)
                        .page(
                            Page::at("/framed", fragment)
                                .layout(|_main: crate::PageMain<Bit>| {
                                    Wired::<CartOfPrefixed>(std::marker::PhantomData)
                                })
                                .until_deploy(),
                        )
                        .locales::<Lang>(),
                );
            });
            assert!(
                framed.contains("page /framed: the Server Island \"cart\""),
                "{framed}"
            );
            // On a site without languages
            let without = stopped(|| {
                let _ = __erase_app(
                    App::new(&GENERATED)
                        .page(Page::at("/cart", load::<CartOfLang>()).until_deploy()),
                );
            });
            assert!(
                without.contains("takes the language type")
                    && without.contains("the site declares no languages"),
                "{without}"
            );
        }

        #[test]
        fn the_key_of_a_kept_page_holds_the_declaration() {
            static KEYED: crate::Generated = crate::Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: &[],
                public_origin: None,
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "0123456789abcdef0123456789abcdef",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            };
            let without = App::new(&KEYED);
            let with = App::new(&KEYED).locales::<Lang>();
            assert_eq!(without.core.html_key, "0123456789abcdef0123456789abcdef");
            assert!(with
                .core
                .html_key
                .starts_with("0123456789abcdef0123456789abcdef-"));
            assert_eq!(with.core.html_key.len(), 32 + 1 + 16);
            // A build without the key keeps no page across deploys, with languages or without
            assert_eq!(App::new(&GENERATED).locales::<Lang>().core.html_key, "");
            // The key of a kept page, the same on both sides of a deploy that keeps the declaration and another on both
            // sides of one that changes it (each change: locale/serve.rs, the_fingerprint_is_what_the_declaration_decides)
            let kept = |app: App| {
                let page = app
                    .core
                    .pages
                    .iter()
                    .find(|page| page.kept.is_some())
                    .expect("the page is kept");
                page.kept_key(html_key(&app))
                    .expect("the build has its key")
            };
            let page = || {
                Page::at("/articles/{id}", article)
                    .cache(Cache::Ttl(3600))
                    .keep_across_deploys(1)
            };
            let lang = || __erase_app(App::new(&KEYED).locales::<Lang>().page(page()));
            assert_eq!(kept(lang()), kept(lang()));
            assert_ne!(
                kept(lang()),
                kept(__erase_app(
                    App::new(&KEYED).locales::<Prefixed>().page(
                        Page::at("/articles/{id}", post)
                            .cache(Cache::Ttl(3600))
                            .keep_across_deploys(1)
                    )
                ))
            );
        }

        fn stopped(build: impl FnOnce() + std::panic::UnwindSafe) -> String {
            let panic = std::panic::catch_unwind(build).expect_err("the manifest stops");
            crate::prerender::panic_text(&panic)
        }

        /// A file in public/ at the exact path of a page in one of its languages stops the manifest, and no other file does
        #[test]
        fn a_file_at_the_path_of_a_page_in_a_language_is_refused() {
            let site = |files: &'static [&'static str]| -> &'static crate::Generated {
                Box::leak(Box::new(crate::Generated {
                    head: "",
                    csp: "default-src 'none'",
                    form_redirects: &[],
                    fixed_files: files,
                    public_origin: None,
                    base_path: "",
                    page_scripts: &[],
                    files: &[],
                    html_key: "",
                    websocket_classes: None,
                    page_styles: &[],
                    lazy_head: None,
                }))
            };
            let page = |path: &str| -> Page { Page::at(path, campaign).until_deploy() };
            let refused = |file: &str, path: &str| {
                format!("page path {file} is also the file public{file} (Static Assets serves the file at that URL before the Worker runs, so the route would never be reached). Remove one of them (the page {path} in a language)")
            };

            // The languages in the order of Locale::ALL, whatever the order of the files. The page before the languages, too
            for (files, path, file) in [
                (&["/ja"] as &[&str], "/", "/ja"),
                (&["/ja/robots.txt"], "/robots.txt", "/ja/robots.txt"),
                (
                    &["/ar/docs/about", "/icon.png", "/ja/docs/about"],
                    "/docs/about",
                    "/ja/docs/about",
                ),
            ] {
                assert_eq!(
                    stopped(|| drop(App::new(site(files)).locales::<Lang>().page(page(path)))),
                    refused(file, path)
                );
                assert_eq!(
                    stopped(|| drop(App::new(site(files)).page(page(path)).locales::<Lang>())),
                    refused(file, path)
                );
            }
            // The default language, when it has a prefix
            assert_eq!(
                stopped(|| drop(
                    App::new(site(&["/en/about"]))
                        .locales::<Prefixed>()
                        .page(Page::at("/about", campaign).until_deploy())
                )),
                refused("/en/about", "/about")
            );

            // A trailing slash, more or less of the path, another case, a prefix that only starts the same, and a
            // {param}, which the file answers for (as at a path without a language)
            for (file, path) in [
                ("/ja/", "/"),
                ("/japan", "/"),
                ("/ja/robots.txt", "/"),
                ("/ja", "/robots.txt"),
                ("/ja/robots.txt.bak", "/robots.txt"),
                ("/ja/robots.txt/x", "/robots.txt"),
                ("/JA/robots.txt", "/robots.txt"),
                ("/japan/robots.txt", "/robots.txt"),
                ("/jarobots.txt", "/robots.txt"),
                ("/ja-jp/robots.txt", "/robots.txt"),
                ("/fr/robots.txt", "/robots.txt"),
                ("/ja/icons/app.png", "/icons/{file}"),
            ] {
                let _ = App::new(site(Box::leak(Box::new([file.to_string().leak() as &str]))))
                    .locales::<Lang>()
                    .page(page(path));
            }
            // A page that is not in the language of the file
            let _ = App::new(site(&["/ja/robots.txt"]))
                .locales::<Lang>()
                .page(page("/robots.txt").unlocalized());
            let _ = App::new(site(&["/ja/robots.txt"]))
                .locales::<Lang>()
                .page(page("/robots.txt").only_in([Lang::En, Lang::Ar]));
        }

        #[test]
        fn the_manifest_stops_what_the_languages_cannot_serve() {
            let at_language_path = stopped(|| {
                let _ = App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(Page::at("/ja/about", campaign).until_deploy());
            });
            assert!(
                at_language_path
                    .contains("page path /ja/about starts with /ja/, the path of the language ja"),
                "{at_language_path}"
            );
            let declared_after = stopped(|| {
                let _ = App::new(&GENERATED)
                    .page(Page::at("/ar/about", fixed).until_deploy())
                    .locales::<Lang>();
            });
            assert!(
                declared_after.contains("route path /ar/about starts with /ar/"),
                "{declared_after}"
            );
            let written = stopped(|| {
                let _ = App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(Page::at("/about", fixed).until_deploy());
            });
            assert!(
                written.contains("writes lang or dir on <html> as text"),
                "{written}"
            );
            // The same when the languages are declared after the page
            let written_before = stopped(|| {
                let _ = App::new(&GENERATED)
                    .page(Page::at("/about", fixed).until_deploy())
                    .locales::<Lang>();
            });
            assert!(written_before.contains("page /about is in each of the site's languages, and its template writes lang or dir on <html> as text"), "{written_before}");
            // What is allowed: a page marked .unlocalized() keeps the language it writes, and can be generated; a page in
            // each language can be generated too, in either order (#302)
            let _ = App::new(&GENERATED)
                .locales::<Lang>()
                .page(Page::at("/about", fixed).prerender().unlocalized());
            let _ = App::new(&GENERATED)
                .locales::<Lang>()
                .page(Page::at("/about", campaign).prerender());
            let _ = App::new(&GENERATED)
                .page(Page::at("/about", campaign).prerender())
                .locales::<Lang>();
            let _ = App::new(&GENERATED).locales::<Lang>().page(
                Page::at("/articles/{id}", article)
                    .prerender_each(|| vec!["/ja/articles/1".into()]),
            );
            // A site without languages is as before: a page writes its language as text
            let _ = App::new(&GENERATED).page(Page::at("/about", fixed).until_deploy());
        }

        #[test]
        fn a_complete_manifest_without_languages_refuses_a_page_that_writes_one() {
            let refused = stopped(|| {
                let _ = __erase_app(
                    App::new(&GENERATED).page(Page::at("/about", campaign).until_deploy()),
                );
            });
            assert!(refused.contains("page /about writes {hermet:lang} or {hermet:dir}, and the site declares no languages"), "{refused}");
            // The languages may come after the page: the manifest is checked when it is complete
            let _ = __erase_app(
                App::new(&GENERATED)
                    .page(Page::at("/about", campaign).until_deploy())
                    .locales::<Lang>(),
            );
            // A page that writes its language as text is as before
            let _ =
                __erase_app(App::new(&GENERATED).page(Page::at("/about", fixed).until_deploy()));
        }

        #[test]
        fn the_default_language_is_the_running_sites_only() {
            // What a form's handler renders on a site with languages is in the site's default language, while the
            // site's work runs; a poll puts back what was there
            let localized = __erase_app(app());
            let work: Boxed<std::result::Result<Response, Reject>> = Box::pin(async {
                Err(Reject::Invalid(InvalidPage::of(&Article {
                    said: "a form's page".into(),
                })))
            });
            let Some(Err(Reject::Invalid(page))) =
                crate::prerender::finished(in_site(&localized, || work))
            else {
                panic!("the handler answers its page")
            };
            assert_eq!(
                page.html,
                "<html lang=\"en\" dir=\"ltr\"><head></head><body>a form's page</body></html>"
            );
            assert!(
                crate::locale::site_default_is_empty(),
                "nothing is left set after the poll"
            );
            // A handler that renders before it returns its future (a closure, not an async fn): that page is in the
            // site's default language too, and nothing is left set once the future is made
            let mut work = in_site(
                &localized,
                || -> Boxed<std::result::Result<Response, Reject>> {
                    let page = InvalidPage::of(&Article {
                        said: "rendered at the call".into(),
                    });
                    Box::pin(async move { Err(Reject::Invalid(page)) })
                },
            );
            assert!(
                crate::locale::site_default_is_empty(),
                "nothing is left set once the work is made"
            );
            let waker = std::task::Waker::noop();
            let std::task::Poll::Ready(Err(Reject::Invalid(page))) = work
                .as_mut()
                .poll(&mut std::task::Context::from_waker(waker))
            else {
                panic!("the handler answers its page")
            };
            assert_eq!(page.html, "<html lang=\"en\" dir=\"ltr\"><head></head><body>rendered at the call</body></html>");
            // A site with languages built and served on this thread, then a site without languages on the same thread:
            // the second has no language to write, and does not take the first one's
            let (page, params, locale) =
                match resolve_get(&localized, "/ja/articles/1", None).unwrap() {
                    ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                        (page, params, locale)
                    }
                    _ => panic!("the article is a page"),
                };
            let load_in = localized
                .core
                .load_in
                .expect("a site with languages calls a load in its language");
            let _ = rendered(crate::prerender::finished(load_in(
                locale,
                "/ja/articles/1",
                &Default::default(),
                &page.body.load,
                Shared {
                    env: None,
                    names: Default::default(),
                },
                params,
                None,
            )));
            let without = Page::at("/about", campaign).until_deploy();
            let html = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::prerender::finished((without.body.load)(
                    Shared {
                        env: None,
                        names: Default::default(),
                    },
                    RouteParams::default(),
                    None,
                ))
            }));
            let Err(panic) = html else {
                panic!("the template of the site without languages stops")
            };
            assert!(crate::prerender::panic_text(&panic).contains("the site declares no languages"));
        }

        #[test]
        fn handlers_polled_in_turn_each_keep_their_sites_default() {
            /// Pending once, then ready: the handler awaits something, and another request runs in between
            struct Yield(bool);
            impl Future for Yield {
                type Output = ();
                fn poll(
                    mut self: Pin<&mut Self>,
                    cx: &mut std::task::Context<'_>,
                ) -> std::task::Poll<()> {
                    if std::mem::replace(&mut self.0, true) {
                        std::task::Poll::Ready(())
                    } else {
                        cx.waker().wake_by_ref();
                        std::task::Poll::Pending
                    }
                }
            }
            let written = || {
                let mut out = String::new();
                out.push_str(crate::locale::__page_lang());
                out.push(' ');
                out.push_str(crate::locale::__page_dir());
                out
            };
            let work = move || -> Pin<Box<dyn Future<Output = (String, String)>>> {
                Box::pin(async move {
                    let before = written();
                    Yield(false).await;
                    (before, written())
                })
            };
            let ja = crate::locale::PageLocale {
                index: 1,
                tag: "ja",
                dir: "ltr",
            };
            let ar = crate::locale::PageLocale {
                index: 2,
                tag: "ar",
                dir: "rtl",
            };
            let mut first = Box::pin(crate::locale::InSite {
                default: ja,
                work: work(),
            });
            let mut second = Box::pin(crate::locale::InSite {
                default: ar,
                work: work(),
            });
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            // first, second, first, second: each poll sets its own and puts back what was there
            assert!(first.as_mut().poll(&mut cx).is_pending());
            assert!(crate::locale::site_default_is_empty());
            assert!(second.as_mut().poll(&mut cx).is_pending());
            assert!(crate::locale::site_default_is_empty());
            let std::task::Poll::Ready(one) = first.as_mut().poll(&mut cx) else {
                panic!("the first handler is done")
            };
            let std::task::Poll::Ready(two) = second.as_mut().poll(&mut cx) else {
                panic!("the second handler is done")
            };
            assert_eq!(one, ("ja ltr".to_string(), "ja ltr".to_string()));
            assert_eq!(two, ("ar rtl".to_string(), "ar rtl".to_string()));
            assert!(crate::locale::site_default_is_empty());
            // A poll inside another (a handler that drives a future of another site) is put back to the outer one
            let mut outer = Box::pin(crate::locale::InSite {
                default: ja,
                work: Box::pin(async move {
                    let mut inner = Box::pin(crate::locale::InSite {
                        default: ar,
                        work: Box::pin(async move { written() })
                            as Pin<Box<dyn Future<Output = String>>>,
                    });
                    let inner_wrote = match inner
                        .as_mut()
                        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                    {
                        std::task::Poll::Ready(text) => text,
                        std::task::Poll::Pending => unreachable!(),
                    };
                    (inner_wrote, written())
                }) as Pin<Box<dyn Future<Output = (String, String)>>>,
            });
            let std::task::Poll::Ready(nested) = outer.as_mut().poll(&mut cx) else {
                panic!("done")
            };
            assert_eq!(nested, ("ar rtl".to_string(), "ja ltr".to_string()));
            assert!(crate::locale::site_default_is_empty());
        }

        /// What `hermet build` compares the site's routes with (#88): the URLs that are rendered, and no other
        #[test]
        fn rendered_pages_are_listed_in_the_languages_they_are_in() {
            let list = |app: App| app.rendered_pages();
            let app = App::new(&GENERATED)
                .locales::<Lang>()
                .page(Page::at("/", campaign).until_deploy())
                .page(Page::at("/articles/{id}", article).until_deploy())
                .page(
                    Page::at("/campaign", campaign)
                        .until_deploy()
                        .only_in([Lang::Ja]),
                )
                .page(
                    Page::at("/plans", campaign)
                        .until_deploy()
                        .only_in([Lang::En]),
                )
                .page(Page::at("/api/status", fixed).until_deploy().unlocalized())
                .page(Page::at("/about", campaign).prerender());
            assert_eq!(list(__erase_app(app)), "/ /ja /ar /articles/{id} /ja/articles/{id} /ar/articles/{id} /ja/campaign /plans /api/status");
            // A prefix on every language: no page is rendered without one
            let app = App::new(&GENERATED)
                .locales::<Prefixed>()
                .page(Page::at("/", status).until_deploy())
                .page(
                    Page::at("/docs/{slug}", status)
                        .until_deploy()
                        .only_in([Prefixed::Ja]),
                )
                .page(Page::at("/api/status", fixed).until_deploy().unlocalized());
            assert_eq!(
                list(__erase_app(app)),
                "/en /ja /ja/docs/{slug} /api/status"
            );
            // No languages, and no page
            assert_eq!(
                list(App::new(&GENERATED).page(Page::at("/status", fixed).until_deploy())),
                "/status"
            );
            assert_eq!(list(App::new(&GENERATED)), "");
        }

        #[test]
        fn a_site_without_languages_has_no_language_to_write() {
            let page = Page::at("/about", campaign).until_deploy();
            let html = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::prerender::finished((page.body.load)(
                    Shared {
                        env: None,
                        names: Default::default(),
                    },
                    RouteParams::default(),
                    None,
                ))
            }));
            let Err(panic) = html else {
                panic!("the template stops")
            };
            let text = crate::prerender::panic_text(&panic);
            assert!(text.contains("the site declares no languages"), "{text}");
        }

        #[test]
        fn localized_get_routing_runs_find_get_once_and_record_lookup_at_most_twice() {
            let app = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .guest_redirect("/login")
                    .page(Page::at("/login", campaign).until_deploy())
                    .page(Page::at("/articles/{id}", article).until_deploy())
                    .page(
                        Page::at("/campaign", campaign)
                            .until_deploy()
                            .only_in([Lang::Ja]),
                    )
                    .page(Page::at("/status", fixed).until_deploy().unlocalized()),
            );

            // Gate prefixed page hit with login_link_in, guest_location_in, and Island locale:
            // exactly one find_get call and zero Accept-Language reads.
            for (path, expected_tag, expected_login) in [
                ("/ja/articles/42", "ja", "/ja/login?next=/ja/articles/42"),
                ("/articles/42", "en", "/login?next=/articles/42"),
                ("/status", "en", "/login?next=/status"),
            ] {
                let mut accept_reads = 0usize;
                let mut read_accept = || {
                    accept_reads += 1;
                    Ok(Some("ar".to_string()))
                };
                let _ = take_find_get_calls();
                let (page, params, locale) =
                    match resolve_get(&app, path, Some(&mut read_accept)).unwrap() {
                        ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                            (page, params, locale)
                        }
                        _ => panic!("{path} should match a page"),
                    };
                assert_eq!(locale.map(|l| l.tag), Some(expected_tag), "{path}");
                assert_eq!(
                    app.login_link_in(path, path, locale)
                        .as_ref()
                        .map(Url::as_str),
                    Some(expected_login),
                    "{path}"
                );
                assert_eq!(
                    app.guest_location_in(path, path, locale)
                        .and_then(std::result::Result::ok)
                        .as_deref(),
                    Some(expected_login),
                    "{path}"
                );
                assert_eq!(
                    <Lang as SiteLocale>::current(locale).tag(),
                    expected_tag,
                    "{path}"
                );
                assert_eq!(
                    take_find_get_calls(),
                    1,
                    "Gate GET {path} must call find_get exactly once"
                );
                assert_eq!(
                    accept_reads, 0,
                    "Gate GET {path} must not read Accept-Language"
                );

                // Renderer GET: resolve_get + load_in must also call find_get exactly once.
                let load_in = app.core.load_in.expect("localized app has load_in");
                let _ = take_find_get_calls();
                let (r_page, r_params, r_locale) = match resolve_get(&app, path, None).unwrap() {
                    ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                        (page, params, locale)
                    }
                    _ => panic!("{path} should match in Renderer"),
                };
                assert!(std::ptr::eq(page, r_page));
                let _ = (
                    params,
                    rendered(crate::prerender::finished(load_in(
                        r_locale,
                        path,
                        &Default::default(),
                        &r_page.body.load,
                        Shared {
                            env: None,
                            names: Default::default(),
                        },
                        r_params,
                        None,
                    ))),
                );
                assert_eq!(
                    take_find_get_calls(),
                    1,
                    "Renderer GET {path} must call find_get exactly once"
                );
            }

            // 404 vs 405 precedence: LocaleNotFound returns 404 before POST-only forms; Unmatched falls through to 405.
            async fn submit(
                _ctx: context::Form,
                _form: crate::FormData,
            ) -> std::result::Result<crate::Redirect, Reject> {
                Err(Reject::BadRequest)
            }
            let app_with_form = __erase_app(
                App::new(&GENERATED)
                    .locales::<Lang>()
                    .page(
                        Page::at("/campaign", campaign)
                            .until_deploy()
                            .only_in([Lang::Ja]),
                    )
                    .form(Form::at("/campaign", submit))
                    .form(Form::at("/only-post", submit)),
            );
            let _ = take_find_get_calls();
            assert!(matches!(
                resolve_get(&app_with_form, "/campaign", None).unwrap(),
                ResolvedGet::LocaleNotFound
            ));
            assert_eq!(take_find_get_calls(), 1);
            assert!(matches!(
                resolve_get(&app_with_form, "/ja/only-post", None).unwrap(),
                ResolvedGet::LocaleNotFound
            ));
            assert_eq!(take_find_get_calls(), 1);
            assert!(matches!(
                resolve_get(&app_with_form, "/only-post", None).unwrap(),
                ResolvedGet::Unmatched
            ));
            assert_eq!(take_find_get_calls(), 1);

            // Unprefixed redirect for Found::Listed: 1 find_get, 1 Accept-Language read, <= 2 record_lookup calls.
            let prefixed = __erase_app(
                App::new(&GENERATED).locales::<Prefixed>().page(
                    Page::at("/posts/{slug}", status)
                        .prerender_each(|| vec!["/en/posts/a".into(), "/ja/posts/a".into()]),
                ),
            );
            let record = hermet_syntax::langs_record::write(
                2,
                &std::collections::BTreeMap::from([("/posts/a".to_string(), 0b11)]),
            )
            .unwrap();
            crate::locale::set_record(Some(record));
            let mut accept_reads = 0usize;
            let mut read_accept = || {
                accept_reads += 1;
                Ok(Some("ja".to_string()))
            };
            let _ = take_find_get_calls();
            let _ = crate::locale::take_record_lookups();
            assert!(
                matches!(resolve_get(&prefixed, "/posts/a", Some(&mut read_accept)).unwrap(), ResolvedGet::Redirect(to) if to == "/ja/posts/a")
            );
            assert_eq!(
                take_find_get_calls(),
                1,
                "unprefixed listed redirect must call find_get once"
            );
            assert_eq!(
                accept_reads, 1,
                "unprefixed listed redirect reads Accept-Language once"
            );
            assert_eq!(
                crate::locale::take_record_lookups(),
                2,
                "unprefixed listed redirect must call record_lookup at most twice"
            );

            // Prefixed listed page hit does not read Accept-Language or langs record.
            let mut accept_reads = 0usize;
            let mut read_accept = || {
                accept_reads += 1;
                Ok(Some("ja".to_string()))
            };
            let _ = take_find_get_calls();
            let _ = crate::locale::take_record_lookups();
            assert!(
                matches!(resolve_get(&prefixed, "/ja/posts/a", Some(&mut read_accept)).unwrap(), ResolvedGet::Matched(GetRoute::Page(_), _, Some(l)) if l.tag == "ja")
            );
            assert_eq!(take_find_get_calls(), 1);
            assert_eq!(accept_reads, 0);
            assert_eq!(crate::locale::take_record_lookups(), 0);
            crate::locale::set_record(None);

            // Unprefixed redirect for Found::Folder (Markdown): 1 find_get, 1 Accept-Language read, <= 2 record_lookup calls.
            #[cfg(feature = "markdown")]
            {
                let dir = out_dir("folder-single-pass");
                let content = dir.join("content");
                for file in ["en/setup.md", "ja/setup.md"] {
                    std::fs::create_dir_all(content.join(file).parent().unwrap()).unwrap();
                    std::fs::write(content.join(file), "# Setup\n").unwrap();
                }
                let content_str: &'static str =
                    Box::leak(content.to_str().unwrap().to_string().into_boxed_str());
                let md_app = __erase_app(App::new(&GENERATED).locales::<Prefixed>().markdown(
                    crate::Markdown::__folder(content_str, "content").at("/docs/"),
                    crate::markdown::page,
                ));
                let md_record = hermet_syntax::langs_record::write(
                    2,
                    &std::collections::BTreeMap::from([("/docs/setup/".to_string(), 0b11)]),
                )
                .unwrap();
                crate::locale::set_record(Some(md_record));
                let mut accept_reads = 0usize;
                let mut read_accept = || {
                    accept_reads += 1;
                    Ok(Some("ja".to_string()))
                };
                let _ = take_find_get_calls();
                let _ = crate::locale::take_record_lookups();
                assert!(
                    matches!(resolve_get(&md_app, "/docs/setup", Some(&mut read_accept)).unwrap(), ResolvedGet::Redirect(to) if to == "/ja/docs/setup/")
                );
                assert_eq!(
                    take_find_get_calls(),
                    1,
                    "unprefixed folder redirect must call find_get once"
                );
                assert_eq!(
                    accept_reads, 1,
                    "unprefixed folder redirect reads Accept-Language once"
                );
                assert_eq!(
                    crate::locale::take_record_lookups(),
                    2,
                    "unprefixed folder redirect must call record_lookup at most twice"
                );
                crate::locale::set_record(None);
                let _ = std::fs::remove_dir_all(dir);
            }
        }

        #[test]
        #[ignore]
        fn bench_localized_get_routing() {
            fn build_localized_app() -> App {
                let mut site = App::new(&GENERATED)
                    .locales::<Lang>()
                    .guest_redirect("/login");
                site = site.page(Page::at("/login", campaign).until_deploy());
                for i in 0..95 {
                    let p = format!("/section-{i}/{{slug}}/{{id}}");
                    site = site.page(Page::at(&p, article).until_deploy());
                }
                site = site.page(Page::at("/articles/{id}", article).until_deploy());
                site = site.page(
                    Page::at("/campaign", campaign)
                        .until_deploy()
                        .only_in([Lang::Ja]),
                );
                site = site.page(Page::at("/status", fixed).until_deploy().unlocalized());
                __erase_app(site)
            }

            fn build_prefixed_listed_app() -> App {
                let mut site = App::new(&GENERATED).locales::<Prefixed>();
                for i in 0..95 {
                    let p = format!("/section-{i}/{{slug}}/{{id}}");
                    site = site.page(Page::at(&p, status).until_deploy());
                }
                site = site.page(
                    Page::at("/posts/{slug}", status)
                        .prerender_each(|| vec!["/en/posts/a".into(), "/ja/posts/a".into()]),
                );
                __erase_app(site)
            }

            fn measure(name: &str, rounds: usize, iters_per_round: usize, mut f: impl FnMut()) {
                for _ in 0..100 {
                    f();
                }
                let mut samples = Vec::with_capacity(rounds);
                for _ in 0..rounds {
                    let start = std::time::Instant::now();
                    for _ in 0..iters_per_round {
                        std::hint::black_box(&mut f)();
                    }
                    samples.push(start.elapsed().as_nanos() as f64 / iters_per_round as f64);
                }
                samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let median = samples[rounds / 2];
                let p95 = samples[(rounds * 95) / 100];
                println!("{name}: median={median:.1}ns p95={p95:.1}ns");
            }

            let app = build_localized_app();
            let prefixed = build_prefixed_listed_app();
            let record = hermet_syntax::langs_record::write(
                2,
                &std::collections::BTreeMap::from([("/posts/a".to_string(), 0b11)]),
            )
            .unwrap();
            crate::locale::set_record(Some(record));

            // Gate prefixed page hit with Islands + guest_redirect (single resolve_get + login_link_in + guest_location_in)
            measure("gate_prefixed_page_with_islands_and_login", 51, 500, || {
                let path = std::hint::black_box("/ja/articles/42");
                let mut read_accept = || Ok(Some("ja".to_string()));
                let (page, params, locale) =
                    match resolve_get(&app, path, Some(&mut read_accept)).unwrap() {
                        ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                            (page, params, locale)
                        }
                        _ => panic!("expected page"),
                    };
                let link = app.login_link_in(path, path, locale);
                let guest = app.guest_location_in(path, path, locale);
                std::hint::black_box((page.pattern.source(), params, link, guest, locale));
            });

            // Renderer prefixed page hit (single resolve_get + load_in with resolved locale)
            let load_in = app.core.load_in.unwrap();
            measure("renderer_prefixed_page", 51, 500, || {
                let path = std::hint::black_box("/ja/articles/42");
                let (page, params, locale) = match resolve_get(&app, path, None).unwrap() {
                    ResolvedGet::Matched(GetRoute::Page(page), params, locale) => {
                        (page, params, locale)
                    }
                    _ => panic!("expected page"),
                };
                let fut = load_in(
                    locale,
                    path,
                    &Default::default(),
                    &page.body.load,
                    Shared {
                        env: None,
                        names: Default::default(),
                    },
                    params,
                    None,
                );
                let _ = std::hint::black_box(fut);
            });

            // Gate unprefixed listed redirect on prefixed-default site (single resolve_get)
            measure("gate_unprefixed_listed_redirect", 51, 500, || {
                let path = std::hint::black_box("/posts/a");
                let mut read_accept = || Ok(Some("ja".to_string()));
                let routed = resolve_get(&prefixed, path, Some(&mut read_accept)).unwrap();
                std::hint::black_box(matches!(routed, ResolvedGet::Redirect(_)));
            });

            crate::locale::set_record(None);
        }

        /// Benchmarks App manifest construction across 50 and 200 routes with static files and locales.
        /// Run with: cargo test --locked --release -p hermet --features locales --lib manifest_build_timing_with_locales -- --ignored --nocapture
        #[test]
        #[ignore = "manual manifest build benchmark"]
        fn manifest_build_timing_with_locales() {
            use std::hint::black_box;
            use std::time::Instant;

            for route_count in [50usize, 200usize] {
                let files_vec: Vec<&'static str> = (0..route_count)
                    .map(|i| {
                        Box::leak(format!("/static-file-{i}.txt").into_boxed_str()) as &'static str
                    })
                    .collect();
                let files: &'static [&'static str] = Box::leak(files_vec.into_boxed_slice());
                let generated: &'static Generated = Box::leak(Box::new(Generated {
                    head: "",
                    csp: "default-src 'none'",
                    form_redirects: &[],
                    fixed_files: files,
                    public_origin: None,
                    base_path: "",
                    page_scripts: &[],
                    files: &[],
                    html_key: "",
                    websocket_classes: None,
                    page_styles: &[],
                    lazy_head: None,
                }));

                let page_paths: Vec<String> = (0..route_count)
                    .map(|i| {
                        if i % 3 == 0 {
                            format!("/p-{i}/{{slug}}")
                        } else {
                            format!("/p-{i}")
                        }
                    })
                    .collect();

                let rounds = 20usize;
                let start = Instant::now();
                for _ in 0..rounds {
                    let mut app = App::new(generated).locales::<Lang>();
                    for p in &page_paths {
                        app = app.page(Page::at(p, campaign).until_deploy());
                    }
                    black_box(&app.core.pages.len());
                }
                let elapsed = start.elapsed();
                let us_per_build = elapsed.as_micros() / rounds as u128;
                eprintln!("manifest_build_with_locales ({route_count} pages, {route_count} fixed_files, 2 locales): {elapsed:?} (~{us_per_build} us/build)");
            }
        }
    }

    struct DummyDoc;
    impl crate::Islands for DummyDoc {}
    impl crate::DocumentTemplate for DummyDoc {}
    impl crate::Template for DummyDoc {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str("<!doctype html><html><head></head><body>ok</body></html>");
        }
    }

    async fn dummy_page(_ctx: context::BundledPage) -> Result<DummyDoc> {
        Ok(DummyDoc)
    }

    #[test]
    fn indexed_routes_dispatch_and_allow_for_across_all_kinds() {
        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }
        async fn get_api(_ctx: context::ApiGet) -> std::result::Result<bool, Reject> {
            Ok(true)
        }
        async fn post_api(
            _ctx: context::ApiPost,
            _body: ApiBody,
        ) -> std::result::Result<Json<bool>, Reject> {
            Ok(Json::new(true))
        }
        async fn hook_handle(
            _ctx: context::Webhook,
            _body: WebhookBody,
        ) -> std::result::Result<(), Reject> {
            Ok(())
        }

        // Unsorted fixed_files slice: App::new must not assume pre-sorted input.
        static UNSORTED: Generated = Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &["/zeta.txt", "/alpha.txt", "/sw.js", "/middle/item.png"],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };

        let app = App::new(&UNSORTED)
            .page(Page::at("/", dummy_page).until_deploy())
            .page(Page::at("/docs/{slug}", dummy_page).until_deploy())
            .page(Page::at("/docs/search", dummy_page).until_deploy())
            .api(Api::get("/api/ping", get_api))
            .api(Api::post("/api/ping", post_api))
            .api(Api::post("/api/only-post", post_api))
            .form(Form::at("/contact", form_handle))
            .webhook(Webhook::at(
                "/hooks/stripe",
                Verify::hmac_sha256("x-sig", "SECRET"),
                hook_handle,
            ));
        // What `hermet build` compares the site's routes with (#88)
        assert_eq!(
            app.endpoints(),
            "GET:/api/ping POST:/api/ping POST:/api/only-post POST:/contact POST:/hooks/stripe"
        );
        assert_eq!(app.rendered_pages(), "/ /docs/{slug} /docs/search");

        // Precedence: fixed beats param regardless of registration order
        let (page, _) = app.find("/docs/search").unwrap();
        assert_eq!(page.pattern.source(), "/docs/search");
        let (page, params) = app.find("/docs/intro").unwrap();
        assert_eq!(page.pattern.source(), "/docs/{slug}");
        assert_eq!(params.get("slug"), Some("intro"));

        // get_pattern_for resolves both fixed GET APIs and trie GET routes
        assert_eq!(
            app.get_pattern_for("/api/ping")
                .map(Pattern::source)
                .as_deref(),
            Some("/api/ping")
        );
        assert_eq!(
            app.get_pattern_for("/docs/search")
                .map(Pattern::source)
                .as_deref(),
            Some("/docs/search")
        );
        assert!(app.get_pattern_for("/api/only-post").is_none());

        // Pages, shared GET APIs and logged-in GET APIs are in one trie: each path leads to its own kind and its own route
        async fn shared_text(_ctx: context::SharedApiGet) -> Result<crate::Text> {
            Ok(crate::Text::plain("x"))
        }
        async fn own_text(
            _ctx: context::LoggedInApiGet,
        ) -> std::result::Result<crate::Text, Reject> {
            Ok(crate::Text::plain("x"))
        }
        let mixed = App::new(&UNSORTED)
            .api(Api::get(logged_in("/x/{id}/own"), own_text))
            .api(Api::get(shared("/x/{id}"), shared_text).cache(Cache::Ttl(60)))
            .page(Page::at("/x/{id}/page", dummy_page).until_deploy())
            .api(Api::get(logged_in("/x/me"), own_text))
            .page(Page::at("/x/about", dummy_page).until_deploy())
            .api(Api::get(shared("/x/feed"), shared_text).cache(Cache::Ttl(60)));
        let found = |path: &str| {
            let (route, params) = mixed.find_get(path)?;
            let (kind, pattern) = match route {
                GetRoute::Page(p) => ("page", &p.pattern),
                GetRoute::Cached(a) => ("shared", &a.pattern),
                GetRoute::LoggedIn(a) => ("logged in", &a.pattern),
            };
            Some((kind, pattern.source(), params.get("id").map(str::to_string)))
        };
        for (path, kind, source, id) in [
            ("/x/about", "page", "/x/about", None),
            ("/x/7/page", "page", "/x/{id}/page", Some("7")),
            ("/x/feed", "shared", "/x/feed", None),
            ("/x/7", "shared", "/x/{id}", Some("7")),
            ("/x/me", "logged in", "/x/me", None),
            ("/x/me/own", "logged in", "/x/{id}/own", Some("me")),
        ] {
            assert_eq!(
                found(path),
                Some((kind, source.to_string(), id.map(str::to_string))),
                "{path}"
            );
        }
        assert_eq!(found("/x/7/none"), None);

        // allow_for reflects exact GET/POST combinations
        assert_eq!(app.allow_for("/docs/search"), "GET, HEAD");
        assert_eq!(app.allow_for("/api/ping"), "GET, HEAD, POST");
        assert_eq!(app.allow_for("/api/only-post"), "POST");
        assert_eq!(app.allow_for("/contact"), "POST");
        assert_eq!(app.allow_for("/hooks/stripe"), "POST");

        // Unsorted fixed_files collision still panics with exact wording
        let err = std::panic::catch_unwind(|| {
            let _ = App::new(&UNSORTED).page(Page::at("/alpha.txt", dummy_page).until_deploy());
        })
        .unwrap_err();
        let msg = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| err.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(
            msg.contains("page path /alpha.txt is also the file public/alpha.txt"),
            "{msg}"
        );

        let sw_err = std::panic::catch_unwind(|| {
            let _ = App::new(&UNSORTED).form(Form::at("/sw.js", form_handle));
        })
        .unwrap_err();
        let sw_msg = sw_err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| sw_err.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(
            sw_msg.contains("form path /sw.js is also the site's Service Worker"),
            "{sw_msg}"
        );
    }

    #[test]
    fn duplicate_shape_panics_across_all_get_and_post_combinations() {
        async fn get_api(_ctx: context::ApiGet) -> std::result::Result<bool, Reject> {
            Ok(true)
        }
        async fn post_api(
            _ctx: context::ApiPost,
            _body: ApiBody,
        ) -> std::result::Result<Json<bool>, Reject> {
            Ok(Json::new(true))
        }
        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }
        async fn hook_handle(
            _ctx: context::Webhook,
            _body: WebhookBody,
        ) -> std::result::Result<(), Reject> {
            Ok(())
        }
        async fn program_handle(
            _ctx: context::ProgramApi,
            _body: ApiBody,
        ) -> std::result::Result<crate::Answer, Reject> {
            Ok(crate::Answer::empty(200))
        }

        static EMPTY: Generated = Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };

        let panic_msg = |f: Box<dyn FnOnce() + std::panic::UnwindSafe>| -> String {
            let err = std::panic::catch_unwind(f).expect_err("expected duplicate route panic");
            err.downcast_ref::<String>()
                .cloned()
                .or_else(|| err.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_default()
        };

        // Every ordered pair of GET routes (page, GET API) rejects identical shapes with exact wording.
        #[derive(Clone, Copy)]
        enum GetKind {
            Page,
            GetApi,
        }
        impl GetKind {
            fn label(self) -> &'static str {
                match self {
                    Self::Page => "page",
                    Self::GetApi => "GET API",
                }
            }
            fn add(self, app: App, path: &str) -> App {
                match self {
                    Self::Page => app.page(Page::at(path, dummy_page).until_deploy()),
                    Self::GetApi => app.api(Api::get(path, get_api)),
                }
            }
        }
        for first in [GetKind::Page, GetKind::GetApi] {
            for second in [GetKind::Page, GetKind::GetApi] {
                let msg = panic_msg(Box::new(move || {
                    let app = first.add(App::new(&EMPTY), "/dup");
                    let _ = second.add(app, "/dup");
                }));
                let expected = format!("{} path /dup has the same shape as /dup, declared earlier (the later one would never be selected)", second.label());
                assert_eq!(msg, expected);
            }
        }

        // Every ordered pair of POST routes (form, POST API, webhook, program API) rejects identical shapes with exact wording.
        #[derive(Clone, Copy)]
        enum PostKind {
            Form,
            PostApi,
            Webhook,
            ProgramApi,
        }
        impl PostKind {
            fn label(self) -> &'static str {
                match self {
                    Self::Form => "form",
                    Self::PostApi => "API",
                    Self::Webhook => "Webhook",
                    Self::ProgramApi => "Program API",
                }
            }
            fn add(self, app: App, path: &str) -> App {
                match self {
                    Self::Form => app.form(Form::at(path, form_handle)),
                    Self::PostApi => app.api(Api::post(path, post_api)),
                    Self::Webhook => app.webhook(Webhook::at(
                        path,
                        Verify::hmac_sha256("x-sig", "SECRET"),
                        hook_handle,
                    )),
                    Self::ProgramApi => app.program_api(crate::ProgramApi::at(
                        path,
                        crate::Callers::anyone(),
                        program_handle,
                    )),
                }
            }
        }
        let post_kinds = [
            PostKind::Form,
            PostKind::PostApi,
            PostKind::Webhook,
            PostKind::ProgramApi,
        ];
        for first in post_kinds {
            for second in post_kinds {
                let msg = panic_msg(Box::new(move || {
                    let app = first.add(App::new(&EMPTY), "/dup");
                    let _ = second.add(app, "/dup");
                }));
                let expected = format!("{} path /dup has the same shape as /dup, declared earlier (the later one would never be selected)", second.label());
                assert_eq!(msg, expected);
            }
        }

        // Sharing a path between one GET route and one POST route is allowed for every pair.
        for get_kind in [GetKind::Page, GetKind::GetApi] {
            for post_kind in post_kinds {
                let app = post_kind.add(get_kind.add(App::new(&EMPTY), "/shared"), "/shared");
                assert_eq!(app.allow_for("/shared"), "GET, HEAD, POST");
                assert_eq!(
                    app.get_pattern_for("/shared")
                        .map(Pattern::source)
                        .as_deref(),
                    Some("/shared")
                );
            }
        }
    }

    #[test]
    fn post_trie_distinguishes_bare_services_and_websocket_get_pattern_precedence() {
        async fn get_api(_ctx: context::ApiGet) -> std::result::Result<bool, Reject> {
            Ok(true)
        }
        async fn post_api(
            _ctx: context::ApiPost,
            _body: ApiBody,
        ) -> std::result::Result<Json<bool>, Reject> {
            Ok(Json::new(true))
        }
        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }
        async fn hook_handle(
            _ctx: context::Webhook,
            _body: WebhookBody,
        ) -> std::result::Result<(), Reject> {
            Ok(())
        }
        async fn program_handle(
            _ctx: context::ProgramApi,
            _body: ApiBody,
        ) -> std::result::Result<crate::Answer, Reject> {
            Ok(crate::Answer::empty(200))
        }

        static EMPTY: Generated = Generated {
            head: "",
            csp: "default-src 'none'",
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: &[],
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        };

        let app = App::new(&EMPTY)
            .page(Page::at("/ws/{slug}", dummy_page).until_deploy())
            .api(Api::get("/ws/status", get_api))
            .api(Api::post("/api/write", post_api))
            .form(Form::at("/contact", form_handle))
            .webhook(Webhook::at(
                "/hooks/stripe",
                Verify::hmac_sha256("x-sig", "SECRET"),
                hook_handle,
            ))
            .program_api(crate::ProgramApi::at(
                "/program/orders",
                crate::Callers::anyone(),
                program_handle,
            ));

        // Bare-service 405 classification via post_trie: ProgramApi is bare (empty 405 body),
        // while Webhook, Form, and POST API are non-bare (plain 405 body).
        let is_bare_405 = |path: &str| -> Option<bool> {
            let (index, _) = app.core.post_trie.lookup(path)?;
            Some(
                matches!(PostIndex::decode(index), PostIndex::Service(i) if app.core.services[i].bare),
            )
        };
        assert_eq!(is_bare_405("/program/orders"), Some(true));
        assert_eq!(is_bare_405("/hooks/stripe"), Some(false));
        assert_eq!(is_bare_405("/contact"), Some(false));
        assert_eq!(is_bare_405("/api/write"), Some(false));
        assert_eq!(is_bare_405("/ws/status"), None);
        assert_eq!(app.allow_for("/program/orders"), "POST");
        assert_eq!(app.allow_for("/hooks/stripe"), "POST");
        assert_eq!(app.allow_for("/ws/status"), "GET, HEAD");

        // get_owner resolves fixed GET APIs via get_api_trie.
        #[cfg(not(target_arch = "wasm32"))]
        {
            assert_eq!(
                app.get_owner("/ws/status", None),
                Some(("the page", "/ws/{slug}".to_string()))
            );
            let own_page = &app.core.pages[0];
            assert_eq!(
                app.get_owner("/ws/status", Some(own_page)),
                Some(("the GET API", "/ws/status".to_string()))
            );
            assert_eq!(app.get_owner("/ws/other", Some(own_page)), None);
        }

        // WebSocket precedence relies on app.get_pattern_for(path) returning the fixed GET API
        // before parameterized pages, so a fixed GET API beats a parameterized WebSocket route `/ws/{room}`.
        let ws_pattern = Pattern::parse("/ws/{room}");
        let status_pat = app
            .get_pattern_for("/ws/status")
            .expect("fixed GET API matches /ws/status");
        assert_eq!(status_pat.source(), "/ws/status");
        assert!(status_pat.beats(&ws_pattern));

        let other_pat = app
            .get_pattern_for("/ws/general")
            .expect("page matches /ws/general");
        assert_eq!(other_pat.source(), "/ws/{slug}");
        assert!(!other_pat.beats(&ws_pattern));
    }

    #[test]
    #[ignore = "manual scaling benchmark, compares elapsed times"]
    fn manifest_build_and_find_get_scaling_regression() {
        use std::hint::black_box;
        use std::time::Instant;

        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }

        fn build_and_time(count: usize) -> (u128, u128) {
            let files_vec: Vec<&'static str> = (0..count)
                .map(|i| Box::leak(format!("/asset-{i}.txt").into_boxed_str()) as &'static str)
                .collect();
            let files: &'static [&'static str] = Box::leak(files_vec.into_boxed_slice());
            let generated: &'static Generated = Box::leak(Box::new(Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: files,
                public_origin: None,
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            }));

            let page_paths: Vec<String> = (0..count)
                .map(|i| {
                    if i % 2 == 0 {
                        format!("/page-{i}")
                    } else {
                        format!("/page-{i}/{{slug}}")
                    }
                })
                .collect();
            let form_paths: Vec<String> = (0..count / 2).map(|i| format!("/form-{i}")).collect();

            let mut build_samples = Vec::with_capacity(5);
            let mut last_app = None;
            for _ in 0..5 {
                let start = Instant::now();
                let mut app = App::new(generated);
                for p in &page_paths {
                    app = app.page(Page::at(p, dummy_page).until_deploy());
                }
                for f in &form_paths {
                    app = app.form(Form::at(f, form_handle));
                }
                build_samples.push(start.elapsed().as_nanos());
                last_app = Some(app);
            }
            build_samples.sort_unstable();

            let app = last_app.unwrap();
            let queries = [
                "/page-0".to_string(),
                format!("/page-{}", count - 2),
                format!("/page-{}/hello", count - 1),
                "/missing/route".to_string(),
            ];
            let mut lookup_samples = Vec::with_capacity(5);
            for _ in 0..5 {
                let start = Instant::now();
                let mut hits = 0usize;
                for _ in 0..300 {
                    for q in &queries {
                        if app.find_get(black_box(q.as_str())).is_some() {
                            hits += 1;
                        }
                    }
                }
                black_box(hits);
                lookup_samples.push(start.elapsed().as_nanos());
            }
            lookup_samples.sort_unstable();
            (build_samples[2], lookup_samples[2])
        }

        let _ = build_and_time(40);
        let (build_40, lookup_40) = build_and_time(40);
        let (build_200, lookup_200) = build_and_time(200);
        let build_40 = build_40.max(1);
        let lookup_40 = lookup_40.max(1);

        // 5x routes and 5x fixed files: quadratic O(N^2 + N*F) grows ~25x, linear grows ~5x.
        assert!(
            build_200 <= build_40 * 14,
            "manifest build regressed toward quadratic scaling: 40 routes={build_40}ns, 200 routes={build_200}ns (ratio={:.2}x)",
            build_200 as f64 / build_40 as f64
        );
        // 5x routes: linear lookup grows ~5x, trie lookup stays near-constant (~1x).
        assert!(
            lookup_200 <= lookup_40 * 3,
            "App::find_get regressed toward linear scaling: 40 routes={lookup_40}ns, 200 routes={lookup_200}ns (ratio={:.2}x)",
            lookup_200 as f64 / lookup_40 as f64
        );
    }

    /// Benchmarks App manifest construction across 50 and 200 routes with static files.
    /// Run with: cargo test --locked --release -p hermet --lib manifest_build_timing_over_50_to_200_routes -- --ignored --nocapture
    #[test]
    #[ignore = "manual manifest build benchmark"]
    fn manifest_build_timing_over_50_to_200_routes() {
        use std::hint::black_box;
        use std::time::Instant;

        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }

        for route_count in [50usize, 200usize] {
            let files_vec: Vec<&'static str> = (0..route_count)
                .map(|i| {
                    Box::leak(format!("/static-file-{i}.txt").into_boxed_str()) as &'static str
                })
                .collect();
            let files: &'static [&'static str] = Box::leak(files_vec.into_boxed_slice());
            let generated: &'static Generated = Box::leak(Box::new(Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: files,
                public_origin: None,
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            }));

            let page_paths: Vec<String> = (0..route_count)
                .map(|i| {
                    if i % 3 == 0 {
                        format!("/p-{i}/{{slug}}")
                    } else {
                        format!("/p-{i}")
                    }
                })
                .collect();
            let form_paths: Vec<String> = (0..route_count / 4).map(|i| format!("/f-{i}")).collect();

            let rounds = 20usize;
            let start = Instant::now();
            for _ in 0..rounds {
                let mut app = App::new(generated);
                for p in &page_paths {
                    app = app.page(Page::at(p, dummy_page).until_deploy());
                }
                for f in &form_paths {
                    app = app.form(Form::at(f, form_handle));
                }
                black_box(app.core.pages.len() + app.core.forms.len());
            }
            let elapsed = start.elapsed();
            let us_per_build = elapsed.as_micros() / rounds as u128;
            eprintln!("manifest_build ({route_count} pages, {} forms, {route_count} fixed_files): {elapsed:?} (~{us_per_build} us/build)", form_paths.len());
        }
    }

    #[test]
    #[ignore = "manual scaling benchmark, compares elapsed times"]
    fn manifest_build_and_post_get_api_scaling_regression() {
        use std::hint::black_box;
        use std::time::Instant;

        async fn get_api(_ctx: context::ApiGet) -> std::result::Result<bool, Reject> {
            Ok(true)
        }
        async fn post_api(
            _ctx: context::ApiPost,
            _body: ApiBody,
        ) -> std::result::Result<Json<bool>, Reject> {
            Ok(Json::new(true))
        }
        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }
        async fn hook_handle(
            _ctx: context::Webhook,
            _body: WebhookBody,
        ) -> std::result::Result<(), Reject> {
            Ok(())
        }
        async fn program_handle(
            _ctx: context::ProgramApi,
            _body: ApiBody,
        ) -> std::result::Result<crate::Answer, Reject> {
            Ok(crate::Answer::empty(200))
        }

        fn build_and_time(count: usize) -> (u128, u128) {
            let generated: &'static Generated = Box::leak(Box::new(Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: &[],
                public_origin: None,
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            }));

            let per_kind = count / 5;
            let get_api_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/api/get-{i}")).collect();
            let form_paths: Vec<String> = (0..per_kind).map(|i| format!("/form-{i}")).collect();
            let post_api_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/api/post-{i}")).collect();
            let webhook_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/hooks/w-{i}")).collect();
            let program_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/program/p-{i}")).collect();

            let mut build_samples = Vec::with_capacity(5);
            let mut last_app = None;
            for _ in 0..5 {
                let start = Instant::now();
                let mut app = App::new(generated);
                for p in &get_api_paths {
                    app = app.api(Api::get(p, get_api));
                }
                for p in &form_paths {
                    app = app.form(Form::at(p, form_handle));
                }
                for p in &post_api_paths {
                    app = app.api(Api::post(p, post_api));
                }
                for p in &webhook_paths {
                    app = app.webhook(Webhook::at(
                        p,
                        Verify::hmac_sha256("x-sig", "SECRET"),
                        hook_handle,
                    ));
                }
                for p in &program_paths {
                    app = app.program_api(crate::ProgramApi::at(
                        p,
                        crate::Callers::anyone(),
                        program_handle,
                    ));
                }
                build_samples.push(start.elapsed().as_nanos());
                last_app = Some(app);
            }
            build_samples.sort_unstable();

            let app = last_app.unwrap();
            let last = per_kind - 1;
            let queries = [
                format!("/api/get-{last}"),
                format!("/form-{last}"),
                format!("/api/post-{last}"),
                format!("/hooks/w-{last}"),
                format!("/program/p-{last}"),
                "/missing/route".to_string(),
            ];
            let mut lookup_samples = Vec::with_capacity(5);
            for _ in 0..5 {
                let start = Instant::now();
                let mut hits = 0usize;
                for _ in 0..300 {
                    for q in &queries {
                        if app.get_pattern_for(black_box(q.as_str())).is_some() {
                            hits += 1;
                        }
                        hits += app.allow_for(black_box(q.as_str())).len();
                    }
                }
                black_box(hits);
                lookup_samples.push(start.elapsed().as_nanos());
            }
            lookup_samples.sort_unstable();
            (build_samples[2], lookup_samples[2])
        }

        let _ = build_and_time(40);
        let (build_40, lookup_40) = build_and_time(40);
        let (build_200, lookup_200) = build_and_time(200);
        let build_40 = build_40.max(1);
        let lookup_40 = lookup_40.max(1);

        eprintln!(
            "post_get_api_scaling: build 40={build_40}ns, 200={build_200}ns ({:.2}x); lookup 40={lookup_40}ns, 200={lookup_200}ns ({:.2}x)",
            build_200 as f64 / build_40 as f64,
            lookup_200 as f64 / lookup_40 as f64,
        );

        // 5x routes: quadratic O(P^2 + G*A) grows ~25x, trie build grows ~5-6x.
        assert!(
            build_200 <= build_40 * 14,
            "POST/GET API manifest build regressed toward quadratic scaling: 40 routes={build_40}ns, 200 routes={build_200}ns (ratio={:.2}x)",
            build_200 as f64 / build_40 as f64
        );
        // 5x routes: linear lookup grows ~5x, trie lookup stays near-constant (~1x).
        assert!(
            lookup_200 <= lookup_40 * 3,
            "POST/GET API lookup regressed toward linear scaling: 40 routes={lookup_40}ns, 200 routes={lookup_200}ns (ratio={:.2}x)",
            lookup_200 as f64 / lookup_40 as f64
        );
    }

    /// Benchmarks App manifest construction and lookup across 50 and 200 GET API / POST routes.
    /// Run with: cargo test --locked --release -p hermet --lib post_get_api_timing_over_50_to_200_routes -- --ignored --nocapture
    #[test]
    #[ignore = "manual post/get-api benchmark"]
    fn post_get_api_timing_over_50_to_200_routes() {
        use std::hint::black_box;
        use std::time::Instant;

        async fn get_api(_ctx: context::ApiGet) -> std::result::Result<bool, Reject> {
            Ok(true)
        }
        async fn post_api(
            _ctx: context::ApiPost,
            _body: ApiBody,
        ) -> std::result::Result<Json<bool>, Reject> {
            Ok(Json::new(true))
        }
        async fn form_handle(
            _ctx: context::Form,
            _form: crate::FormData,
        ) -> std::result::Result<Redirect, Reject> {
            Err(Reject::BadRequest)
        }
        async fn hook_handle(
            _ctx: context::Webhook,
            _body: WebhookBody,
        ) -> std::result::Result<(), Reject> {
            Ok(())
        }
        async fn program_handle(
            _ctx: context::ProgramApi,
            _body: ApiBody,
        ) -> std::result::Result<crate::Answer, Reject> {
            Ok(crate::Answer::empty(200))
        }

        for route_count in [50usize, 200usize] {
            let generated: &'static Generated = Box::leak(Box::new(Generated {
                head: "",
                csp: "default-src 'none'",
                form_redirects: &[],
                fixed_files: &[],
                public_origin: None,
                base_path: "",
                page_scripts: &[],
                files: &[],
                html_key: "",
                websocket_classes: None,
                page_styles: &[],
                lazy_head: None,
            }));

            let per_kind = route_count / 5;
            let get_api_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/api/get-{i}")).collect();
            let form_paths: Vec<String> = (0..per_kind).map(|i| format!("/form-{i}")).collect();
            let post_api_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/api/post-{i}")).collect();
            let webhook_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/hooks/w-{i}")).collect();
            let program_paths: Vec<String> =
                (0..per_kind).map(|i| format!("/program/p-{i}")).collect();

            let rounds = 20usize;
            let start = Instant::now();
            let mut last_app = None;
            for _ in 0..rounds {
                let mut app = App::new(generated);
                for p in &get_api_paths {
                    app = app.api(Api::get(p, get_api));
                }
                for p in &form_paths {
                    app = app.form(Form::at(p, form_handle));
                }
                for p in &post_api_paths {
                    app = app.api(Api::post(p, post_api));
                }
                for p in &webhook_paths {
                    app = app.webhook(Webhook::at(
                        p,
                        Verify::hmac_sha256("x-sig", "SECRET"),
                        hook_handle,
                    ));
                }
                for p in &program_paths {
                    app = app.program_api(crate::ProgramApi::at(
                        p,
                        crate::Callers::anyone(),
                        program_handle,
                    ));
                }
                black_box(app.core.apis.len() + app.core.forms.len() + app.core.services.len());
                last_app = Some(app);
            }
            let build_us = start.elapsed().as_micros() / rounds as u128;

            let app = last_app.unwrap();
            let last = per_kind - 1;
            let queries = [
                format!("/api/get-{last}"),
                format!("/form-{last}"),
                format!("/api/post-{last}"),
                format!("/hooks/w-{last}"),
                format!("/program/p-{last}"),
                "/missing/route".to_string(),
            ];
            let iters = 2_000usize;
            let start = Instant::now();
            let mut acc = 0usize;
            for _ in 0..iters {
                for q in &queries {
                    if app.get_pattern_for(black_box(q.as_str())).is_some() {
                        acc += 1;
                    }
                    acc += app.allow_for(black_box(q.as_str())).len();
                }
            }
            black_box(acc);
            let total_lookups = (iters * queries.len()) as u128;
            let ns_per_lookup = start.elapsed().as_nanos() / total_lookups;
            eprintln!("post_get_api_bench ({route_count} routes = {per_kind}x5): build ~{build_us} us/build, lookup ~{ns_per_lookup} ns/query");
        }
    }
}
