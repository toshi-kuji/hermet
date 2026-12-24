//! A test site, not a sample (Issue #136): pages and APIs for the people an application of Cloudflare Access lets in
//! (`cloudflare_access`), beside pages and APIs for the site's own members (`logged_in`, `only_for`).
//!
//! `tests/verify.mjs` runs the built Worker in workerd, with a stand-in for the team's keys that it controls, and sends
//! tokens of its own: which are let in, and what happens when the keys change or cannot be read. `tests/dev.mjs` runs
//! `hermet dev` with and without `--access-email`.
//!
//! The team and the AUD tags are made up. No application of Cloudflare is behind them.

mod bindings {
    hermet::bindings!();
}

mod pages {
    /// The one document of every page here.
    pub struct Page {
        pub title: &'static str,
    }
    hermet::template!(Page, "pages/page.html");

    pub async fn open() -> hermet::Result<Option<Page>> {
        Ok(Some(Page { title: "Open to everyone" }))
    }

    pub async fn staff() -> hermet::Result<Option<Page>> {
        Ok(Some(Page { title: "For the staff" }))
    }
}

mod gate {
    use hermet::{context, ApiBody, Json, Member, Reject, Text, User};

    pub const EDITOR: Member = Member::new("editor");

    /// The person of the request, as Cloudflare Access gave it: `[subject, email]`
    pub async fn who(ctx: context::AccessApiGet) -> Result<Text, Reject> {
        let who = ctx.identity();
        Ok(Text::json(&[who.subject(), who.email()])?)
    }

    /// The person and the body: `[subject, email, body]`
    pub async fn price(ctx: context::AccessApiPost, body: ApiBody) -> Result<Json<(String, String, u32)>, Reject> {
        let who = ctx.identity();
        Ok(Json::new((who.subject().to_string(), who.email().to_string(), body.json()?)))
    }

    /// Whom the site's own session names
    pub async fn member(ctx: context::LoggedInApiGet) -> Result<Text, Reject> {
        Ok(Text::json(&ctx.session().user.id)?)
    }

    /// Logs the user in the body in, as an editor
    pub async fn login(ctx: context::ApiPost, body: ApiBody) -> Result<Json<bool>, Reject> {
        let cookie = ctx.sessions().start(User { id: body.json()? }, EDITOR, &[]).await?;
        Ok(Json::new(true).set_cookie(cookie))
    }
}

mod manifest {
    use hermet::{cloudflare_access, logged_in, only_for, AccessApp, Api, App, Cache, Go, Limit, Page, Sessions};

    use crate::bindings::{BRAKE, SESSIONS};
    use crate::{gate, pages};

    const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
    /// A second application of the same team
    const OWNERS: AccessApp = AccessApp::new("bookstore", "9a0e2f6b5d1c4837a6b9c0d1e2f30415263748596a7b8c9d0e1f2a3b4c5d6e7f");
    /// An application of another team
    const ELSEWHERE: AccessApp = AccessApp::new("elsewhere", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");

    pub fn app() -> App {
        App::new(hermet::generated!())
            .sessions(Sessions::kv(SESSIONS).members([gate::EDITOR]))
            .page(Page::at("/", pages::open).until_deploy())
            .page(Page::at("/staff", pages::staff).cache(Cache::Ttl(300)).cloudflare_access(STAFF))
            // Both an editor of the site and a person of the application
            .page(Page::at("/staff/editors", pages::staff).until_deploy().only_for([gate::EDITOR]).cloudflare_access(STAFF))
            // Two redirects in a row, the second at a page Access decides on: a visitor is sent to that page, and learns
            // where it leads only when let in
            .page(Page::at("/first", pages::open).until_deploy().redirect_with(|_, _| Go::to("/staff/second")))
            .page(Page::at("/staff/second", pages::staff).until_deploy().cloudflare_access(STAFF).redirect_with(|_, _| Go::to("/staff")))
            .api(Api::get(cloudflare_access(STAFF, "/staff/me.json"), gate::who))
            .api(Api::get(cloudflare_access(OWNERS, "/owners/me.json"), gate::who))
            .api(Api::get(cloudflare_access(ELSEWHERE, "/elsewhere/me.json"), gate::who))
            .api(Api::post(cloudflare_access(STAFF, "/staff/price"), gate::price))
            .api(Api::get(cloudflare_access(STAFF, "/staff/limited.json"), gate::who).limit(Limit::brake(BRAKE).per_client()))
            .api(Api::get(logged_in("/member/me.json"), gate::member))
            .api(Api::get(only_for([gate::EDITOR], "/member/editor.json"), gate::member))
            .api(Api::post("/member/login", gate::login))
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
