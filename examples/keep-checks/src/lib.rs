//! A test site, not a sample (2026-12-08; Issue #165): which cached responses a deploy ends, and which it keeps.
//!
//! Every response says when it was rendered (milliseconds), so a request answered from the cache shows the time of the
//! render that made the entry:
//! - `/kept`: `.cache(Cache::Ttl(…)).keep_across_deploys(…)`. Kept across deploys;
//! - `/timed`: `.cache(Cache::Ttl(3600))`. Ends at the deploy;
//! - `/fixed`: `.until_deploy()`. Ends at the deploy;
//! - `/stamp.txt`: a public text with `Cache::Ttl(3600)`. Ends at the deploy;
//! - `GET /build`: which build answers (not cached);
//! - `POST /purge`: `Purge::Page("/kept")`.
//!
//! Three values are read at build time, so that a deploy can change one thing and nothing else:
//! - `KEEP_CHECK_BUILD`: what `/build` answers. Rust alone changes: the kept page stays;
//! - `KEEP_CHECK_VERSION`: the version of `/kept` (default 1). Raised: the page is rendered again;
//! - `KEEP_CHECK_TTL`: the seconds of `/kept` (default 3600). Changed: the page is rendered again.
//!
//! The fourth change is a template: `src/pages/stamp.html`. Changed, the build's value is another, and `/kept` is rendered again.
//!
//! `tests/local.cjs` runs the site on `hermet dev` (one run stands for one deploy); `tests/deploys.cjs` deploys it to
//! Cloudflare several times and looks at the same data center before and after each.

pub mod pages {
    pub struct StampView {
        kind: &'static str,
        made: String,
    }
    hermet::template!(StampView, "pages/stamp.html");

    fn stamp(kind: &'static str) -> hermet::Result<StampView> {
        Ok(StampView { kind, made: worker::Date::now().as_millis().to_string() })
    }

    pub async fn kept() -> hermet::Result<StampView> {
        stamp("kept")
    }

    pub async fn timed() -> hermet::Result<StampView> {
        stamp("timed")
    }

    pub async fn fixed() -> hermet::Result<StampView> {
        stamp("fixed")
    }

    pub async fn text(_shared: hermet::Shared, _params: hermet::RouteParams) -> hermet::Result<Option<hermet::Text>> {
        Ok(Some(hermet::Text::plain(format!("text {}\n", worker::Date::now().as_millis()))))
    }
}

mod gate {
    use hermet::{ApiBody, Deps, GetDeps, Json, Purge, Query, Reject, Session, Url};

    /// `GET /build` → the value of KEEP_CHECK_BUILD this Worker was built with.
    pub async fn build(_deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<&'static str, Reject> {
        Ok(option_env!("KEEP_CHECK_BUILD").unwrap_or(""))
    }

    /// `POST /purge` → purges `/kept` and answers the outcome.
    pub async fn purge(deps: Deps, _session: Option<Session>, _body: ApiBody) -> Result<Json<String>, Reject> {
        let page = Url::local("/kept").ok_or(Reject::BadRequest)?;
        let outcome = deps.purge(&[Purge::Page(page)]).await?;
        Ok(Json::new(format!("{outcome:?}")))
    }
}

mod manifest {
    use hermet::{Api, App, Cache, Download, Page};

    use crate::{gate, pages};

    /// A whole number given at build time, or `default`.
    fn number(text: Option<&str>, default: u32) -> u32 {
        text.map_or(default, |t| t.parse().unwrap_or_else(|_| panic!("not a whole number: {t:?}")))
    }

    pub fn app() -> App {
        let version = number(option_env!("KEEP_CHECK_VERSION"), 1);
        let ttl = number(option_env!("KEEP_CHECK_TTL"), 3600);
        App::new(hermet::generated!())
            .page(Page::at("/kept", pages::kept).cache(Cache::Ttl(ttl)).keep_across_deploys(version))
            .page(Page::at("/timed", pages::timed).cache(Cache::Ttl(3600)))
            .page(Page::at("/fixed", pages::fixed).until_deploy())
            .download(Download::public("/stamp.txt", pages::text).cache(Cache::Ttl(3600)))
            .api(Api::get("/build", gate::build))
            .api(Api::post("/purge", gate::purge))
    }
}

mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(manifest::app(), req, env, ctx).await
    }

    /// Renderer: cache enabled.
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(manifest::app(), req, env, ctx).await
    }
}
