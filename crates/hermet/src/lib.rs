//! Hermet: a lightweight SSR/Islands framework on Cloudflare Workers (plan chapter 3).
//!
//! The step 1 version. It holds only what is needed to run one page, one Server Island, and one Client Island.

use std::sync::OnceLock;

mod access;
mod binding;
mod cache;
pub mod context;
mod data;
mod download;
mod flow;
mod form;
mod http;
pub mod locale;
#[cfg(feature = "markdown")]
pub mod markdown;
/// Without the `markdown` feature, `hermet::markdown!` says what to turn on, instead of "cannot find macro"
#[cfg(not(feature = "markdown"))]
#[macro_export]
macro_rules! markdown {
    ($($any:tt)*) => {
        compile_error!("hermet::markdown! needs the markdown feature: features = [\"markdown\"] on the hermet dependency in the site's Cargo.toml")
    };
}
mod identity;
mod images;
mod prerender;
mod program;
mod queue;
mod redirect;
mod registry;
mod room_check;
mod route;
mod session;
mod upload;
mod value;
mod webhook;
mod websocket;

pub use access::{
    decide, form_login_next, form_sent_from, login_location, only_for_mistake, Access, Member,
    Session, User,
};
pub use cache::{
    cache_tag_header, page_path, path_tag, purge_batches, purge_body, purge_rate_limited, tag_key,
    valid_tag, Cache, CachePolicy, Purge, PurgeBatch, PURGE_BODY_MAX, PURGE_ITEMS_PER_CALL,
    PURGE_PATH, PURGE_QUEUE_SCHEMA, PURGE_QUEUE_TABLE, SHARED_RENDERER_TAG, UNTIL_DEPLOY_TTL,
};
pub use data::{binding_refusal, is_shared, read_only_sql, shared_kv_conflict, shared_r2_allows};
pub use download::{
    content_disposition, parse_range, public_file_browser_cache, range_for_method, range_request,
    shared_renderer_age_secs, single_range, usable_range, ByteRange, FileKind, RangeRequest, Text,
    TextKind, PUBLIC_FILE_BROWSER_MAX_AGE, RANGE_NUMBER_MAX, TEXT_CSP,
};
pub use flow::{allowed_header, owned_header, ExtraHeaders, Flow, HeaderRefused, Status};
pub use form::{
    FormInput, FormNumber, FormReader, FormState, ListRules, NumberRules, Reason, TextRules,
};
pub use hermet_macros::{asset_url, build_time, html, static_url, template, FormInput, Locale};
pub use http::{
    allow_header, cookie_value, island_query, names_status_429, origin_allowed,
    same_origin_request, websocket_origin_allowed, Cookie, FormData, BODY_LIMIT, ISLAND_QUERY_MAX,
    ISLAND_QUERY_VALUE_MAX,
};
pub use identity::{AccessApp, AccessIdentity};
pub use locale::{Dir, Locale, NoLocale, PagePath, PagePathRefused, Prefix};
#[cfg(feature = "locales")]
pub use locale::{OnlyIn, Unlocalized};
#[cfg(feature = "markdown")]
pub use markdown::{Markdown, MarkdownEntry, MarkdownPage};
pub use prerender::prerender_refusal;
pub use prerender::PrerenderUrl;
#[cfg(not(target_arch = "wasm32"))]
pub use prerender::{
    render_main, write_prerendered, write_sitemap, write_sitemap_dated, PUBLIC_ORIGIN_ENV,
};
pub use program::{Answer, BearerToken, BodyLimit, Callers, ProgramApi, PROGRAM_BODY_LIMIT_MAX};
pub use redirect::{resolve as resolve_redirect, Go, Resolved, REDIRECT_MAX_HOPS};
pub use route::{
    best_match, fixed_file_refusal, normalize_path, reserved_path, MissingRouteParam, Pattern,
    RouteParams, RESERVED_SEGMENTS,
};
pub use session::{
    ended_key, ended_ref_key, marker_ttl_secs, parse_session_cookie, revoked_by, revoked_key,
    session_cookie_mac, session_cookie_value, session_expired, session_id_from, session_key,
    session_ref, session_values_ok, session_version_ok, set_target, unseen_end_until_ms, user_tag,
    valid_session_id, SessionCookie, SetRefused, SESSION_COOKIE, SESSION_FORMAT_VERSION,
    SESSION_TTL_MAX_DAYS, SESSION_VALUES_LIMIT,
};
pub use upload::{IncomingFile, SentFile, Upload};
pub use value::{
    escape_attr, escape_text, placeholder_content, shared_placeholder_name, AttrValue, Closed,
    DocumentTemplate, EmbeddableTemplate, ExternalUrl, Islands, LocalUrl, Markup, PageMarkup,
    PlaceholderContent, Srcset, SrcsetField, SrcsetUrl, SrcsetValue, Template, TextValue,
    TrustedHtml, Url,
};
pub use webhook::{
    constant_time_eq, hmac_sha256, verify_hmac, verify_stripe, VerifyError, WEBHOOK_BODY_LIMIT,
    WEBHOOK_TOLERANCE_SECS,
};
pub use websocket::{
    __websocket_route_at, __websocket_route_entry, read_websocket_message, websocket_message_size,
    websocket_object_name, websocket_object_name_parts, websocket_route_id_ok, ClosedConnection,
    Connection, DisconnectError, MessageTooLarge, Room, RoomCall, RoomNameTooLong, RoomSendError,
    RoomStorage, WebSocketAt, WebSocketClasses, WebSocketClose, WebSocketRoomObject,
    WebSocketRoute, WebSocketSendError, REVOCATION_RECORD, WEBSOCKET_CLASSES,
    WEBSOCKET_MESSAGE_MAX, WEBSOCKET_ROOM_BINDING, WEBSOCKET_ROOM_NAME_MAX,
    WEBSOCKET_ROUTES_SECTION, WEBSOCKET_ROUTE_ID_MAX,
};

mod limit;
mod members;
pub use limit::{
    combined_limits, limit_key, limit_key_hash, Brake, Counted, Exact, ExactWindow, Limit,
    LimitFor, Per, LIMITS_SWEEP_SQL, LIMITS_TABLE_SQL, LIMITS_TAKE_SQL,
};
pub use members::{
    Closing, OperationId, OperationRefused, SessionDisconnect, WebSocketRegistryObject,
    WEBSOCKET_CLOSE_REMOVED, WEBSOCKET_CLOSE_SESSION_ENDED, WEBSOCKET_REGISTRY_BINDING,
};

mod login;
pub use login::{
    login_address, login_code_from, login_code_typed, login_id_ok, login_mac, login_request_key,
    CodeRefused, LoginCode, LoginMessage, LOGIN_ADDRESS_MAX, LOGIN_ANSWER_SQL, LOGIN_ASK_SQL,
    LOGIN_CODES_PER_HOUR, LOGIN_CODE_DIGITS, LOGIN_CODE_TRIES, LOGIN_COOKIE,
    LOGIN_DROP_ANSWERS_SQL, LOGIN_KIND_CODE, LOGIN_MINUTES, LOGIN_READ_ANSWER_SQL,
    LOGIN_SWEEP_ANSWERS_SQL, LOGIN_SWEEP_SQL, LOGIN_TABLES_SQL, LOGIN_TRY_SQL, LOGIN_USE_SQL,
    LOGIN_WRONG_PER_HOUR,
};

mod runtime;
pub use runtime::*;

pub use binding::{
    Ai, Assets, BindingName, Consumer, DurableObject, Email, Images, Kv, Queue, RateLimit, D1, R2,
};
pub use images::{ImageRoute, ImageRouteAt, OriginalName};
pub use queue::{MessageOf, QueueSender};

/// Values decided by the build (hermet-build). Loaded with `hermet::generated!()`.
pub struct Generated {
    /// The `<script>` placed at `{hermet:head}`
    pub head: &'static str,
    /// A Content-Security-Policy built from hashes only (plan chapter 11). The policy the site sends also allows the images and
    /// the fonts that `asset_url!` names, which are known once the site is compiled: [`App::new`] adds them
    pub csp: &'static str,
    /// External origins a form submission may redirect to (`form_redirects` in Cargo.toml). The same normalized list as the CSP `form-action`
    pub form_redirects: &'static [&'static str],
    /// The URLs of the files in the site's `public/` (`/favicon.ico`). Static Assets answers them before the Worker runs,
    /// so the manifest stops a route written at one of them
    pub fixed_files: &'static [&'static str],
    /// The site's public origin (`Config::public_origin` in cloudflare.rs, for the mode that was built): `https://example.com`.
    /// With it, pages get `<link rel="canonical">` and static generation writes `sitemap.xml`. `None` when the mode
    /// declares none, and in a render package of its own (`run_static`), which reads no configuration: there, static
    /// generation passes the origin to the render program (`HERMET_PUBLIC_ORIGIN`)
    pub public_origin: Option<&'static str>,
    /// The path of its host the site is served under (`Config::base_path` in cloudflare.rs, for the mode that was
    /// built): `/blog`, or empty for a site at the root. In a render package of its own it is what the build of the
    /// site gave (`HERMET_BASE_PATH`)
    pub base_path: &'static str,
    /// The Client Island JS that is loaded only on the pages that have its element (`<script for="x-chart">`): the
    /// Shared Renderer takes the others out of a page's `<head>`, and the Gate sends one ahead of a Server Island's fragment
    /// that has the element. Empty for a site that declares none: its pages are sent as they were rendered
    pub page_scripts: &'static [ElementScript<'static>],
    /// The files the render program writes with its pages, as (URL, body): the Client Island JS, the modules and the
    /// site's CSS file (`css = "external"`) of a render package of its own (`run_static`), whose build has no public
    /// folder to write them to, and the modules the render program made ([`built_modules`]). Empty in a site's own package: its build writes them
    /// (the Worker does not carry them)
    pub files: &'static [(&'static str, &'static str)],
    /// One value for what a page's HTML depends on outside the page's own Rust: the files the site serves, its
    /// Content-Security-Policy, its templates, its public origin and the release number of Hermet. A page kept across deploys
    /// (`Page::keep_across_deploys`) is cached under it: a build with another value renders the page again. Empty where
    /// no site was built (a check of the code alone)
    pub html_key: &'static str,
    /// Set by the build for a mode whose Worker exports Hermet's two classes for WebSocket routes
    /// (`WebSockets::Enabled`, `WebSockets::DisabledKeepData`): what tells the record of a member's connections that
    /// a session ended. It does not depend on the manifest registering a route, because the rooms can hold
    /// connections of a route the manifest no longer has. `None` in every other build, whose Worker carries none of
    /// that code
    pub websocket_classes: Option<&'static WebSocketClasses>,
    /// Per-template scoped stylesheets loaded only on pages containing one of their renamed local classes: the
    /// Shared Renderer (or static generation after `assemble`) drops the others from a page's `<head>`, and the Gate
    /// prepends any needed by a streamed Server Island fragment. The shared base stylesheet is not listed here.
    pub page_styles: &'static [PageStyle<'static>],
    /// Site-wide lazy-island head metadata (`load="hover"`, `load="visible"`, `load="media …"`): when a page has no
    /// lazy custom element, no `data-island` placeholder, and no retained `<script type="module">`, the Shared
    /// Renderer (or static generation after `assemble`) drops the inline loader, and also drops
    /// `<script type="importmap">` when the site has no `src/modules/` entries. `None` when the site declares no
    /// deferred Client Island scripts.
    pub lazy_head: Option<LazyHead<'static>>,
}

/// For HTML a site converts at build time (Markdown, for example), before [`built_html`]: the `id`s a converter wrote
/// and the links to them get the `c-` prefix trusted HTML asks for, on one page and from one page to another. Only a
/// render program has them, as it alone has `built_html`.
#[cfg(not(target_arch = "wasm32"))]
pub use hermet_syntax::{collect_content_ids, rewrite_content_anchors};
pub use hermet_syntax::{ElementScript, LazyHead, PageStyle};
#[cfg(not(target_arch = "wasm32"))]
pub use prerender::{built_html, built_modules};

static HEAD: OnceLock<&'static str> = OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    /// The `<head>` of the pages being written, when it is not the site's (`with_head`). Only static generation sets it
    static HEAD_OF_PAGES: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// The contents of `{hermet:head}`. Called by templates.
pub fn head() -> &'static str {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(head) = HEAD_OF_PAGES.get() {
        return head;
    }
    HEAD.get().copied().unwrap_or("")
}

/// Runs `f` with `head` as the contents of `{hermet:head}`, and puts back what it was: static generation renders and
/// writes the pages of a folder that has CSS of its own with it. A template writes [`head`] into the page as it is
/// rendered, so the head has to be the folder's then, and again when the rendered page is checked against it.
/// `None` is the site's head. The Worker has no such thing: its pages have one head.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(feature = "markdown"), allow(dead_code))]
pub(crate) fn with_head<T>(head: Option<&'static str>, f: impl FnOnce() -> T) -> T {
    struct PutBack(Option<&'static str>);
    impl Drop for PutBack {
        fn drop(&mut self) {
            HEAD_OF_PAGES.set(self.0);
        }
    }
    let _put_back = PutBack(HEAD_OF_PAGES.replace(head));
    f()
}

static BASE_PATH: OnceLock<&'static str> = OnceLock::new();

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    /// The base path of a test, which shares its process with the others
    static BASE_PATH_OF_TEST: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// The path the site is served under (`/blog`), or empty at the root of its host. Called by templates, and where a URL of
/// the site is written ([`hermet_syntax::base_path`]). Not an API.
#[doc(hidden)]
pub fn __base_path() -> &'static str {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    if let Some(base) = BASE_PATH_OF_TEST.get() {
        return base;
    }
    BASE_PATH.get().copied().unwrap_or_else(base_path_of_build)
}

/// The base path before anything has set it: a program that renders at build time can make a part of a page
/// (`Markup::of`) before it writes the first page. A build gives the base path to the program in the environment, and
/// Cargo gives a site's tests what the site's build script says (`hermet_build::run_site`).
#[cfg(not(target_arch = "wasm32"))]
fn base_path_of_build() -> &'static str {
    static GIVEN: OnceLock<String> = OnceLock::new();
    GIVEN.get_or_init(|| {
        [
            hermet_syntax::base_path::BASE_PATH_ENV,
            "HERMET_SITE_BASE_PATH",
        ]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|base| !base.is_empty()))
        .unwrap_or_default()
    })
}

/// A Worker has no environment of a build. `cached_app!` sets the base path before the manifest runs.
#[cfg(target_arch = "wasm32")]
fn base_path_of_build() -> &'static str {
    ""
}

/// What the build script of the crate that calls it says (`hermet_build::run_site`; nothing for a site without a base
/// path), so that a part made in the manifest before `App::new` has the base path too. Not an API.
#[doc(hidden)]
#[macro_export]
macro_rules! __set_base_path_of_site {
    () => {
        if let Some(base) = option_env!("HERMET_SITE_BASE_PATH") {
            $crate::set_base_path(base);
        }
    };
}

#[doc(hidden)]
pub fn set_base_path(base: &'static str) {
    let _ = BASE_PATH.set(base);
}

/// Runs a test of a site at `base`.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn with_base_path<T>(base: &'static str, f: impl FnOnce() -> T) -> T {
    struct PutBack(Option<&'static str>);
    impl Drop for PutBack {
        fn drop(&mut self) {
            BASE_PATH_OF_TEST.set(self.0);
        }
    }
    let _put_back = PutBack(BASE_PATH_OF_TEST.replace(Some(base)));
    f()
}

#[doc(hidden)]
pub fn set_head(head: &'static str) {
    let _ = HEAD.set(head);
}

/// What the build decided, with the policy the site's `asset_url!` ask for. Which files they name is known once the site is
/// compiled, after the policy was written: the build writes the answer into the Wasm, and `App::new` reads it here
/// ([`hermet_syntax::ASSETS_POLICY_MARK`]). On the build machine the policy is the written one, and static generation adds
/// the same to the headers of the generated pages.
pub(crate) fn with_named_files(generated: &'static Generated) -> &'static Generated {
    #[cfg(not(target_arch = "wasm32"))]
    return generated;
    #[cfg(target_arch = "wasm32")]
    {
        const MARK: &str = hermet_syntax::ASSETS_POLICY_MARK;
        static KINDS: [u8; MARK.len() + 3] = {
            let mut text = [b'0'; MARK.len() + 3];
            let mut i = 0;
            while i < MARK.len() {
                text[i] = MARK.as_bytes()[i];
                i += 1;
            }
            text[MARK.len() + 1] = b' ';
            text
        };
        thread_local! {
            // One for each `Generated`, however often the site makes its `App`
            static WITH_FILES: std::cell::RefCell<Vec<(&'static Generated, &'static Generated)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        // SAFETY: a reference to a static is valid to read. Volatile, so that the compiler does not take the digits it sees
        // for the ones that will be there
        let kinds = unsafe { std::ptr::read_volatile(&KINDS) };
        let (images, fonts) = (kinds[MARK.len()] == b'1', kinds[MARK.len() + 2] == b'1');
        if !images && !fonts {
            return generated;
        }
        WITH_FILES.with_borrow_mut(|made| {
            if let Some((_, with)) = made.iter().find(|(from, _)| std::ptr::eq(*from, generated)) {
                return *with;
            }
            let with: &'static Generated = Box::leak(Box::new(Generated {
                csp: hermet_syntax::csp_with_files(generated.csp, images, fonts).leak(),
                ..*generated
            }));
            made.push((generated, with));
            with
        })
    }
}

/// A file of `assets/` that code on the build machine names (`asset_url!`): told to the build when this is the render
/// program of static generation, which publishes it ([`hermet_syntax::PRERENDER_ASSETS_ENV`]). Not an API.
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub fn __asset_named(package: &str, rel: &str, url: &str) {
    use std::{collections::BTreeSet, io::Write, sync::Mutex};
    static TOLD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let Some(list) = std::env::var_os(hermet_syntax::PRERENDER_ASSETS_ENV) else {
        return;
    };
    let line = format!("{package}\t{rel}\t{url}\n");
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if told.contains(&line) {
        return;
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&list)
        .and_then(|mut f| f.write_all(line.as_bytes()));
    if let Err(e) = written {
        panic!("cannot write {}: {e}", list.to_string_lossy());
    }
    told.insert(line);
}

/// Loads the file that the site's build.rs created with `hermet_build::run_site` (or `run_static` for a native rendering package).
#[macro_export]
macro_rules! generated {
    () => {{
        // The JS and CSS files the build wrote to the public directory, in a section of the Wasm of its own (not in the
        // Worker's memory): `hermet build`, `hermet dev` and `hermet deploy` look for each of them there
        #[cfg(target_arch = "wasm32")]
        const _: () = {
            #[used]
            #[unsafe(link_section = "hermet_public_files")]
            static FILES: [u8; include_bytes!(concat!(env!("OUT_DIR"), "/hermet_public_files")).len()] = *include_bytes!(concat!(env!("OUT_DIR"), "/hermet_public_files"));
        };
        // What the site's CSS names in assets/, beside what each asset_url! writes (hermet_syntax::ASSETS_SECTION)
        #[cfg(target_arch = "wasm32")]
        const _: () = {
            #[used]
            #[unsafe(link_section = "hermet_assets")]
            static NAMED: [u8; include_bytes!(concat!(env!("OUT_DIR"), "/hermet_assets")).len()] = *include_bytes!(concat!(env!("OUT_DIR"), "/hermet_assets"));
        };
        static GENERATED: $crate::Generated = include!(concat!(env!("OUT_DIR"), "/hermet_gen.rs"));
        &GENERATED
    }};
}

/// Builds the site's [`App`] once per Worker isolate and reuses the cached `Rc<App>` across `gate`, `gate_with`,
/// `shared_renderer`, `scheduled`, `queue` and `incoming_email`.
#[macro_export]
macro_rules! cached_app {
    ($build:expr) => {{
        $crate::__set_base_path_of_site!();
        $crate::cached_app($build)
    }};
}

/// Builds the site's [`Middleware`] once per Worker isolate and reuses the cached `Rc<Middleware>` in `gate_with`.
#[macro_export]
macro_rules! cached_middleware {
    ($build:expr) => {{
        $crate::cached_middleware($build)
    }};
}
