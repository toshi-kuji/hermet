//! The App manifest (plan 5.4): the entry points (pages, public text, forms, APIs) and the member definitions.

use hermet::{
    bundled, logged_in, only_for, shared, Api, App, Cache, Form, Limit, Page, Sessions, Verify,
    Webhook,
};

use crate::{api, feeds, laws, members::READER, pages, session};

/// How long statute pages stay in the Shared Renderer cache (seconds). After loading an amendment, purge by the per-statute tag.
const LAW_TTL: u32 = 3600;

fn law_tags(p: &hermet::RouteParams) -> Vec<String> {
    vec![
        "laws".to_string(),
        format!("law-{}", p.get("slug").unwrap_or_default()),
    ]
}

/// Its limit counts by connecting IP before the Gate (`src/lib.rs`).
pub const LOGIN_PATH: &str = "/login";

pub fn app() -> App {
    let app = App::new(hermet::generated!())
        // The site's one D1, declared so that pages' Loads may read it (SELECT only, through Shared). The users' tables
        // (favorites, subscriptions) are in the same database and are read and written through bindings() (plan chapter 13)
        .shared_d1(laws::DB)
        // The R2 location that serves the same files to everyone: only under shared/ in AUDIO. Members-only audio ({slug}/{num}.mp3) lives outside it
        .shared_r2(api::audio::BUCKET, api::audio::SHARED_PREFIX)
        // Sessions: the cookie holds only the ID; the contents are in KV (plan 7.3, D9)
        .sessions(Sessions::kv(session::KV).ttl_days(7).members([READER]))
        .guest_redirect("/login")
        .page(
            Page::at("/laws", pages::law_list::page())
                .cache(Cache::Ttl(LAW_TTL))
                .tags(|_| vec!["laws".to_string()]),
        )
        .page(
            Page::at("/law/{slug}", pages::law_index::page())
                .cache(Cache::Ttl(LAW_TTL))
                .tags(law_tags)
                .not_found_ttl(60),
        )
        .page(
            Page::at("/law/{slug}/{num}", pages::article::page())
                .cache(Cache::Ttl(LAW_TTL))
                .tags(law_tags)
                .not_found_ttl(60),
        )
        .page(Page::at("/login", pages::login::page()).until_deploy())
        // Public text (plan 12.1, D32 stage 2). Cached by the Shared Renderer like pages; Hermet adds the CSP sandbox
        .api(Api::get(bundled("/robots.txt"), feeds::robots).until_deploy())
        .api(
            Api::get(shared("/sitemap.xml"), feeds::sitemap)
                .cache(Cache::Ttl(LAW_TTL))
                .tags(|_| vec!["laws".to_string()]),
        )
        // Routes for checks (tests/text.cjs). Even when the {name} public text is registered before the fixed paths at the same depth,
        // the fixed paths (the page and the XML) win (fixed on 2026-11-19 after review feedback)
        .api(Api::get(bundled("/checks/{name}"), feeds::route_check).until_deploy())
        .page(Page::at("/checks/route-page", pages::route_check::page()).until_deploy())
        // XML for checks (it deliberately contains a <script>; tests/text.cjs)
        .api(Api::get(bundled("/checks/xml-script.xml"), feeds::xml_script_check).until_deploy())
        .form(Form::at(LOGIN_PATH, api::auth::login))
        .form(Form::at("/logout", api::auth::logout))
        // For checks: explicit entry points that redirect to an external site (Redirect::external)
        .form(Form::at("/checks/go-external", api::auth::go_external))
        .form(Form::at("/checks/go-undeclared", api::auth::go_undeclared))
        .form(
            Form::at("/favorites/toggle", api::favorites::toggle)
                .limit(Limit::brake(crate::bindings::FAVORITES_BRAKE).per_client()),
        )
        // Webhook example (plan 12.1, D33): verifies the signature (same format as Stripe), then accepts plan changes
        .webhook(Webhook::at(
            "/webhooks/demo",
            Verify::stripe(api::billing::SECRET),
            api::billing::subscription_changed,
        ))
        // Sets the fake payment provider's "current state" (for tests; signed), and for comparison, versions that do not process one event at a time (they reproduce the hole; do not copy them)
        .webhook(Webhook::at(
            "/webhooks/provider",
            Verify::stripe(api::billing::SECRET),
            api::billing::provider_set,
        ))
        .webhook(Webhook::at(
            "/webhooks/check-unlocked",
            Verify::stripe(api::billing::SECRET),
            api::billing::subscription_changed_unlocked,
        ))
        .webhook(Webhook::at(
            "/webhooks/check-per-user",
            Verify::stripe(api::billing::SECRET),
            api::billing::subscription_changed_per_user,
        ))
        // Entry point for checks: a webhook whose secret is not set rejects everything with 500 (tests/webhook.cjs)
        .webhook(Webhook::at(
            "/webhooks/unset",
            Verify::stripe("DEMO_WEBHOOK_SECRET_UNSET"),
            api::billing::subscription_changed,
        ))
        // Entry point for checks: 500 even when the first secret is missing and only the .or secret exists (does not hide a forgotten new secret)
        .webhook(Webhook::at(
            "/webhooks/first-unset",
            Verify::stripe("DEMO_WEBHOOK_SECRET_UNSET").or(api::billing::SECRET),
            api::billing::subscription_changed,
        ))
        .api(Api::get("/api/plan", api::billing::plan))
        // For checks: the webhook signing secret cannot be read from the site's code (Bindings)
        .api(Api::get(
            "/checks/webhook-secret",
            api::billing::webhook_secret_check,
        ))
        // The same file for everyone: article read-aloud (the public audio; cached by the Shared Renderer, which also handles Range; continues D32)
        .api(
            Api::get(shared("/audio-shared/{slug}/{num}"), api::audio::shared)
                .cache(Cache::Ttl(86400))
                .tags(law_tags)
                .not_found_ttl(60),
        )
        // For checks: the same audio with a Shared Renderer TTL of 120 seconds. Shows the browser max-age shrinking to match the time left in the Shared Renderer cache (tests/audio-shared.cjs)
        .api(
            Api::get(shared("/checks/audio-ttl/{slug}/{num}"), api::audio::shared)
                .cache(Cache::Ttl(120)),
        )
        // For checks: a public entry point that returns a key outside the declared location (shared/). Shows Hermet returning 500 without reading it (tests/audio-shared.cjs)
        .api(Api::get(shared("/checks/audio-outside"), api::audio::outside).cache(Cache::Ttl(60)))
        // Per-user files: article read-aloud (members only; the session is checked on every Range request; plan 12.1, D32 stage 3)
        .api(Api::get(
            only_for([READER], "/audio/{slug}/{num}"),
            api::audio::article,
        ))
        // Entry point for checks: guests cannot get it even without only_for (tests/audio.cjs)
        .api(Api::get(
            logged_in("/checks/private-default"),
            api::audio::private_default,
        ))
        // A read-only GET API (plan 12.1, D32 stage 1). Not cached; same site only
        .api(Api::get("/api/favorites", api::favorites::list));
    local_checks(app)
}

/// For checks: a name registered only in .or() cannot be read from Bindings either (tests/webhook-or-only.cjs).
/// Registered only in the Worker for local tests (feature local-checks). Production builds do not include this route
#[cfg(feature = "local-checks")]
fn local_checks(app: App) -> App {
    app.webhook(Webhook::at(
        "/webhooks/or-only",
        Verify::stripe(api::billing::SECRET).or(api::billing::OR_ONLY),
        api::billing::noop,
    ))
}

#[cfg(not(feature = "local-checks"))]
fn local_checks(app: App) -> App {
    app
}
