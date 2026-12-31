//! A test site, not a sample (2026-12-08; Issues #165 and #222): which cached responses a deploy ends, and which it keeps.
//!
//! Every response says when it was rendered (milliseconds), so a request answered from the cache shows the time of the
//! render that made the entry:
//! - `/kept`: `.cache(Cache::Ttl(…)).keep_across_deploys(…)`. Kept across deploys;
//! - `/framed`: a kept page with Server Islands, one in the page (`who`) and one in its layout (`note-a` or `note-b`).
//!   Its shared HTML is kept across deploys; the Islands run at each request, in the build that answers;
//! - `/timed`: `.cache(Cache::Ttl(3600))`. Ends at the deploy;
//! - `/fixed`: `.until_deploy()`. Ends at the deploy;
//! - `/stamp.txt`: a public text with `Cache::Ttl(3600)`. Ends at the deploy;
//! - `/stamp.csv`: the same as a public file, which answers a Range. Ends at the deploy;
//! - `/answer/page/{how}`, `/answer/islands/{how}` (with the Server Island `who`), `/answer/text/{how}` and
//!   `/answer/file/{how}`: the site's own 404 (`none`) and 500 (`error`). Each load writes a line to the log;
//! - `GET /build`: which build answers (not cached);
//! - `POST /purge`: `Purge::Page("/kept")`.
//!
//! Four values are read at build time, so that a deploy can change one thing and nothing else:
//! - `KEEP_CHECK_BUILD`: what `/build` answers, and what the Island `who` shows. Rust alone changes: the kept pages
//!   stay, and the Island shows the new build;
//! - `KEEP_CHECK_VERSION`: the version of `/kept` (default 1). Raised: the page is rendered again;
//! - `KEEP_CHECK_TTL`: the seconds of `/kept` (default 3600). Changed: the page is rendered again;
//! - `KEEP_CHECK_LAYOUT`: the layout of `/framed`, `a` (default) or `b`. Both layouts' templates are in every build, so
//!   the build's value stays the same; what changes is which Server Islands the page has, and it is rendered again.
//!
//! The fifth change is a template: `src/pages/stamp.html`. Changed, the build's value is another, and `/kept` is rendered again.
//!
//! `tests/local.mjs` runs the site on `hermet dev` (one run stands for one deploy); `tests/deploys.mjs` deploys it to
//! Cloudflare several times and looks at the same data center before and after each. `tests/versions.mjs` runs the build as
//! two versions of the Worker at once, as while a deploy spreads: the Gate of one reaches the Shared Renderer of the other.

/// The two layouts of `/framed` and the Server Islands. Each layout has an Island of its own name.
pub mod components {
    use hermet::{context, PageMain, PageMarkup, Result};

    pub struct LayoutA {
        main: PageMarkup,
    }
    hermet::template!(LayoutA, "components/layout_a.html", islands { "note-a": note_a });

    pub struct LayoutB {
        main: PageMarkup,
    }
    hermet::template!(LayoutB, "components/layout_b.html", islands { "note-b": note_b });

    pub fn layout_a<V: hermet::Template>(main: PageMain<V>) -> LayoutA {
        LayoutA {
            main: main.into_markup(),
        }
    }

    pub fn layout_b<V: hermet::Template>(main: PageMain<V>) -> LayoutB {
        LayoutB {
            main: main.into_markup(),
        }
    }

    pub struct Note {
        layout: &'static str,
    }
    hermet::template!(Note, "components/note.html");

    async fn note_a(_ctx: context::ServerIsland) -> Result<Note> {
        Ok(Note { layout: "a" })
    }

    async fn note_b(_ctx: context::ServerIsland) -> Result<Note> {
        Ok(Note { layout: "b" })
    }

    pub struct Who {
        build: &'static str,
    }
    hermet::template!(Who, "components/who.html");

    /// The Island in the page: which build runs it (KEEP_CHECK_BUILD). It is Rust, so a deploy that changes it leaves
    /// the page's shared HTML in the cache.
    pub async fn who(_ctx: context::ServerIsland) -> Result<Who> {
        Ok(Who {
            build: option_env!("KEEP_CHECK_BUILD").unwrap_or(""),
        })
    }
}

pub mod pages {
    pub struct StampView {
        kind: &'static str,
        made: String,
    }
    hermet::template!(StampView, "pages/stamp.html");

    fn stamp(kind: &'static str) -> hermet::Result<StampView> {
        Ok(StampView {
            kind,
            made: worker::Date::now().as_millis().to_string(),
        })
    }

    pub struct FramedView {
        made: String,
    }
    hermet::template!(FramedView, "pages/framed.html", islands { "who": crate::components::who });

    pub async fn framed() -> hermet::Result<FramedView> {
        Ok(FramedView {
            made: worker::Date::now().as_millis().to_string(),
        })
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

    pub async fn text(_ctx: hermet::context::SharedApiGet) -> hermet::Result<Option<hermet::Text>> {
        Ok(Some(hermet::Text::plain(format!(
            "text {}\n",
            worker::Date::now().as_millis()
        ))))
    }

    pub async fn file(_ctx: hermet::context::SharedApiGet) -> hermet::Result<Option<hermet::File>> {
        Ok(Some(hermet::File::bytes(
            hermet::FileKind::Csv,
            format!("made,{}\n", worker::Date::now().as_millis()).into_bytes(),
        )))
    }

    /// A load that finds nothing (`none`), or fails (anything else). The line in the log is how a test counts the calls.
    fn answer<T>(what: &str, how: &str) -> hermet::Result<Option<T>> {
        worker::console_log!("load of {what}/{how}");
        if how == "none" {
            return Ok(None);
        }
        Err(worker::Error::RustError(
            "this load fails, for the test".into(),
        ))
    }

    pub async fn answer_page(ctx: hermet::context::Page) -> hermet::Result<Option<StampView>> {
        answer("page", ctx.params().require("how")?)
    }

    pub async fn answer_islands(ctx: hermet::context::Page) -> hermet::Result<Option<FramedView>> {
        answer("islands", ctx.params().require("how")?)
    }

    pub async fn answer_text(
        ctx: hermet::context::SharedApiGet,
    ) -> hermet::Result<Option<hermet::Text>> {
        answer("text", ctx.params().require("how")?)
    }

    pub async fn answer_file(
        ctx: hermet::context::SharedApiGet,
    ) -> hermet::Result<Option<hermet::File>> {
        answer("file", ctx.params().require("how")?)
    }
}

mod gate {
    use hermet::{context, ApiBody, Json, Purge, Reject, Url};

    /// `GET /build` → the value of KEEP_CHECK_BUILD this Worker was built with.
    pub async fn build(_ctx: context::ApiGet) -> Result<&'static str, Reject> {
        Ok(option_env!("KEEP_CHECK_BUILD").unwrap_or(""))
    }

    /// Only the test runner can purge the deployed page. Refuse requests even before the secret is set.
    pub async fn purge(ctx: context::ApiPost, body: ApiBody) -> Result<Json<String>, Reject> {
        let key = ctx
            .bindings()
            .secret("KEEP_CHECK_PURGE")
            .map_err(|_| Reject::Forbidden)?;
        if key.is_empty() || body.json::<String>()? != key {
            return Err(Reject::Forbidden);
        }
        let page = Url::local("/kept").ok_or(Reject::BadRequest)?;
        let outcome = ctx.purge(&[Purge::Page(page)]).await?;
        Ok(Json::new(format!("{outcome:?}")))
    }
}

mod manifest {
    use hermet::{shared, Api, App, Cache, Page};

    use crate::{components, gate, pages};

    /// A whole number given at build time, or `default`.
    fn number(text: Option<&str>, default: u32) -> u32 {
        text.map_or(default, |t| {
            t.parse()
                .unwrap_or_else(|_| panic!("not a whole number: {t:?}"))
        })
    }

    pub fn app() -> App {
        let version = number(option_env!("KEEP_CHECK_VERSION"), 1);
        let ttl = number(option_env!("KEEP_CHECK_TTL"), 3600);
        // The layout is chosen at build time: the page, its version and its seconds are the same in both
        let framed = Page::at("/framed", pages::framed);
        let framed = match option_env!("KEEP_CHECK_LAYOUT") {
            None | Some("a") => framed.layout(components::layout_a).cache(Cache::Ttl(3600)),
            Some("b") => framed.layout(components::layout_b).cache(Cache::Ttl(3600)),
            Some(other) => panic!("KEEP_CHECK_LAYOUT is a or b, not {other:?}"),
        };
        App::new(hermet::generated!())
            .page(
                Page::at("/kept", pages::kept)
                    .cache(Cache::Ttl(ttl))
                    .keep_across_deploys(version),
            )
            .page(framed.keep_across_deploys(1))
            .page(Page::at("/timed", pages::timed).cache(Cache::Ttl(3600)))
            .page(Page::at("/fixed", pages::fixed).until_deploy())
            .api(Api::get(shared("/stamp.txt"), pages::text).cache(Cache::Ttl(3600)))
            .api(Api::get(shared("/stamp.csv"), pages::file).cache(Cache::Ttl(3600)))
            .page(Page::at("/answer/page/{how}", pages::answer_page).cache(Cache::None))
            .page(
                Page::at("/answer/islands/{how}", pages::answer_islands)
                    .layout(components::layout_a)
                    .cache(Cache::None),
            )
            .api(Api::get(shared("/answer/text/{how}"), pages::answer_text).cache(Cache::None))
            .api(Api::get(shared("/answer/file/{how}"), pages::answer_file).cache(Cache::None))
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
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Shared Renderer: cache enabled.
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }
}
