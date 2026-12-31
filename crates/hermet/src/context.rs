//! What a handler receives, as one value: `ctx: context::ServerIsland`, `ctx: context::Page` (#316, #317).
//!
//! The type names the entry point, and the completion of `ctx.` is the list of what that entry point may do. What it
//! may not do is not there: a page has no session, since its HTML is shared; a Server Island cannot end a session or
//! purge, since a GET arrives when someone merely follows a link.
//!
//! | Context | Received by | Has |
//! |---|---|---|
//! | [`Page`] | a page's `load`, the same for everyone | `params()`, `shared()` |
//! | [`BundledPage`] | a page's `load`, the same for everyone, from what is in the Worker alone | `params()` |
//! | [`MemberPage`] | a page's `load`, per member type (`only_for`) | `params()`, `shared()`, `member()` |
//! | [`BundledMemberPage`] | a page's `load`, per member type, from what is in the Worker alone | `params()`, `member()` |
//! | [`ServerIsland`] | a Server Island's render function | `session()`, `params()`, `bindings()`, `shared()`, `cookie()`, `login_url()` |
//! | [`ServerIslandWithQuery`] | the same, registered `with query(…)` | the same, and `query()` |
//! | [`Form`] | the handler of a form (`Form::at`, `Form::upload`), beside the form's values | `session()`, `shared()`, the methods of `Deps`, and, on a site with languages, `locale()`, `invalid_page(…)` |
//! | [`ApiGet`] | the handler of a GET API at a path alone (`Api::get`) | `session()`, `query()`, `bindings()`, `shared()`, `cookie()` |
//! | [`ApiPost`] | the handler of a POST API (`Api::post`) at a path alone, beside the body | `session()`, `shared()`, and the methods of `Deps` |
//! | [`LoggedInApiPost`] | the handler of a POST API for a logged-in user (`Api::post` at [`logged_in(…)`](crate::logged_in) or [`only_for(…)`](crate::only_for)), beside the body | the same; `session()` is a `&Session` |
//! | [`LoggedInApiGet`] | the handler of a GET API for a logged-in user (`Api::get` at [`logged_in(…)`](crate::logged_in) or [`only_for(…)`](crate::only_for)) | `session()`, `params()`, `query()`, `bindings()`, `shared()`, `cookie()` |
//! | [`SharedApiGet`] | the handler of a GET API that is the same for everyone (`Api::get` at [`shared(…)`](crate::shared)) | `params()`, `shared()` |
//! | [`BundledApiGet`] | the same, from what is in the Worker alone (`Api::get` at [`bundled(…)`](crate::bundled)) | `params()` |
//! | [`WebSocket`] | the function of a WebSocket route that chooses the room (`websocket_route!`) | `session()`, `params()`, `bindings()`, `shared()`, `cookie()` |
//! | [`Webhook`] | the handler of a webhook (`Webhook::at`), beside the verified body | `bindings()`, `shared()`, `purge(…)`, `email(…)`, `queue(…)`, `ai(…)`, `room(…)`, `revoke_user(…)` |
//! | [`ProgramApi`] | the handler of an API for programs (`ProgramApi::at`), beside the body | the same as [`Webhook`], and `caller()`, `header(…)`, `limit(…)`, `limit_exact(…)` |
//! | [`CallerCheck`] | the function that says who a token's sender is (`Callers::checked`), beside the token | `bindings()`, `shared()` |
//! | [`Queue`] | a queue's consumer (`App::consumer`, `App::consumer_concurrent`), beside the message | the same as [`Webhook`] |
//! | [`IncomingEmail`] | the handler of incoming email (`App::incoming_email`), beside the message | `bindings()`, `shared()`, `limit(…)`, `limit_exact(…)`, `purge(…)`, `email(…)`, `queue(…)`, `ai(…)`, `room(…)` |
//! | [`Cron`] | the scheduled job (`App::cron`) | `shared_d1(…)`, `shared_kv(…)`, `bindings()`, `purge_later(…)`, `email(…)`, `queue(…)`, `ai(…)`, `room(…)` |
//! | [`Room`] | the callbacks of a WebSocket route (`.opened(…)`, `.message(…)`, `.closed(…)`, `.from_handler(…)`), beside the connection and the message | `route_id()`, `room_name()`, `send_to_room(…)`, `storage()` |
//! | [`Login`] | the functions of an `EmailLogin` declared `.with_locale::<Lang>()` | `locale()`, `invalid_page(…)`, `invalid_page_in_layout(…)` |
//!
//! "Bundled" is the word Hermet uses for what is built into the Worker and reads no store at a request
//! (`PageBody::bundled`, `Api::get(bundled(…), …)`). A page whose `load` takes a bundled context can be cached until the next
//! deploy (`.until_deploy()`); a [`BundledPage`] can also be generated at build time (`.prerender()`). So can a page whose
//! `load` takes nothing at all, `async fn load() -> Result<View>`: it is a bundled page that needs no route values. A page per member
//! type cannot: the Gate has to see the member type of each request (the manifest refuses `.only_for(…)` on a generated page).
//!
//! | Context | `.cache(…)` | `.until_deploy()` | `.prerender()` |
//! |---|---|---|---|
//! | [`Page`] | yes | no | no |
//! | [`BundledPage`] | yes | yes | yes |
//! | [`MemberPage`] | yes | no | no |
//! | [`BundledMemberPage`] | yes | yes | no (refused at startup) |
//!
//! A page goes in the site's layout with `Page::at(pattern, load).layout(f)`, for every context (for a page per member type,
//! before or after `.only_for(…)`). A [`PageBody`](crate::PageBody) takes the same contexts, without a language:
//! `PageBody::new` takes [`Page`], `PageBody::bundled` [`BundledPage`], `PageBody::per_member` [`MemberPage`], and
//! `PageBody::per_member_bundled` [`BundledMemberPage`].
//!
//! The contexts of a page ([`Page`], [`BundledPage`], [`MemberPage`], [`BundledMemberPage`]), of a Server Island
//! ([`ServerIsland`], [`ServerIslandWithQuery`]), of a form ([`Form`]) and of a login ([`Login`]) have a type argument for
//! the site's languages (Issue #302), with a default for a site that declares none ([`NoLocale`]): `context::Page` is
//! `context::Page<NoLocale>`, and `context::ServerIsland` is `context::ServerIsland<NoLocale>`. A site without languages
//! writes the types without it, as above. The other contexts have none. ([`Room`]'s type argument is
//! what the route sends to browsers.)
//!
//! A context holds what Hermet gives the handler. What was sent (the body of a request, the message of a queue) is apart
//! from it, as the argument after it: `async fn add(ctx: context::ApiPost, body: ApiBody)`,
//! `async fn notify(ctx: context::Queue, job: Notify)`.
//!
//! A context is the only thing Hermet gives a handler: the functions of before (`load(shared, params)`, an Island with
//! `deps, session, params`) do not compile. A `load` that needs none of what a page may read takes no argument.
//!
//! A method of the same name means the same thing on every context that has it, and has the same signature there:
//! `ctx.shared()` is a `&Shared` on a page and in a Server Island alike, and `ctx.params()` a `&RouteParams`. One differs:
//! `ctx.session()` is an `Option<&Session>`, and on [`LoggedInApiGet`] and [`LoggedInApiPost`] a `&Session`, since a guest never
//! reaches those handlers.
//!
//! A closure names no type for its context. An entry point with one kind of handler gives it (`Webhook::at(path, verify, |ctx, body| …)`),
//! and for a page or an API the kind is written on the path. `Api::get(logged_in("/receipt.pdf"), |ctx| …)` has a [`LoggedInApiGet`],
//! `Api::post(logged_in("/api/cart"), |ctx, body| …)` a [`LoggedInApiPost`], and at a path alone they have an [`ApiGet`] and an
//! [`ApiPost`]. For a page ([`Route`](crate::Route)): `Page::at(shared("/products"), |ctx| …)` has a
//! [`Page`], [`bundled`](crate::bundled) a [`BundledPage`], [`per_member`](crate::per_member) a [`MemberPage`], and
//! [`per_member_bundled`](crate::per_member_bundled) a [`BundledMemberPage`], each in the site's language type when the path
//! is from [`App::routes`](crate::App::routes). `Form::at(path, |ctx, form| …)` has a [`Form`]. On a site with languages, a form's
//! closure says whether it reads the language: with the path from [`Routes::form`](crate::Routes::form) it does, and one that
//! reads none is `|ctx: context::Form, form|`.
//!
//! What a context does not have does not compile:
//!
//! ```compile_fail,E0599
//! // A page has no session: its HTML is shared. What is per visitor goes in a Server Island
//! fn session(ctx: hermet::context::Page) { let _ = ctx.session(); }
//! ```
//!
//! ```compile_fail,E0599
//! // A bundled page reads no store at a request
//! fn shared(ctx: hermet::context::BundledPage) { let _ = ctx.shared(); }
//! ```
//!
//! ```compile_fail,E0599
//! // A page for everyone has no member type
//! fn member(ctx: hermet::context::Page) { let _ = ctx.member(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn member(ctx: hermet::context::BundledPage) { let _ = ctx.member(); }
//! ```
//!
//! ```compile_fail,E0599
//! // A bundled page per member type reads no store either
//! fn shared(ctx: hermet::context::BundledMemberPage) { let _ = ctx.shared(); }
//! ```
//!
//! ```compile_fail,E0599
//! // An Island receives the page's query only when it is registered `with query(…)`
//! fn query(ctx: hermet::context::ServerIsland) { let _ = ctx.query(); }
//! ```
//!
//! ```compile_fail,E0599
//! // An Island cannot end a session or purge
//! fn sessions(ctx: hermet::context::ServerIsland) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! // A GET API cannot end a session: a GET arrives when someone merely follows a link
//! fn sessions(ctx: hermet::context::ApiGet) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor purge the shared cache
//! fn purge(ctx: hermet::context::ApiGet) { let _ = ctx.purge(&[]); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor send an email
//! const MAIL: hermet::Email = hermet::Email::binding("MAIL");
//! fn email(ctx: hermet::context::ApiGet) { let _ = ctx.email(MAIL); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor send to a queue
//! const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
//! fn queue(ctx: hermet::context::ApiGet) { let _ = ctx.queue(JOBS); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor call a model of Workers AI
//! const AI: hermet::Ai = hermet::Ai::binding("AI");
//! fn call(ctx: hermet::context::ApiGet) { let _ = ctx.ai(AI); }
//! ```
//!
//! ```compile_fail,E0599
//! // Only a Server Island is on a page that a login can return to
//! fn login_url(ctx: hermet::context::ApiGet) { let _ = ctx.login_url(); }
//! ```
//!
//! ```compile_fail,E0614
//! // There is no way from it to what a POST has
//! fn deps(ctx: &hermet::context::ApiGet) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // A POST API has no query: its values come in the body
//! fn query(ctx: hermet::context::ApiPost) { let _ = ctx.query(); }
//! ```
//!
//! ```compile_fail,E0631
//! // The handler of a GET API cannot take what a POST may do
//! async fn list(_ctx: hermet::context::ApiPost) -> Result<u8, hermet::Reject> { Ok(0) }
//! let _ = hermet::Api::get("/api/list", list);
//! ```
//!
//! ```compile_fail,E0593
//! // An API takes its context, not the arguments of before
//! async fn list(_deps: hermet::Deps, _session: Option<hermet::Session>, _query: hermet::Query) -> Result<u8, hermet::Reject> { Ok(0) }
//! let _ = hermet::Api::get("/api/list", list);
//! ```
//!
//! ```compile_fail,E0593
//! async fn add(_deps: hermet::Deps, _session: Option<hermet::Session>, _body: hermet::ApiBody) -> Result<hermet::Json<u8>, hermet::Reject> { Ok(hermet::Json::new(0)) }
//! let _ = hermet::Api::post("/api/add", add);
//! ```
//!
//! ```compile_fail,E0599
//! // A GET API for a logged-in user cannot end a session
//! fn call(ctx: hermet::context::LoggedInApiGet) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor purge the shared cache
//! fn call(ctx: hermet::context::LoggedInApiGet) { let _ = ctx.purge(&[]); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor send an email
//! const MAIL: hermet::Email = hermet::Email::binding("MAIL");
//! fn call(ctx: hermet::context::LoggedInApiGet) { let _ = ctx.email(MAIL); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor send to a queue
//! const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
//! fn call(ctx: hermet::context::LoggedInApiGet) { let _ = ctx.queue(JOBS); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor call a model of Workers AI
//! const AI: hermet::Ai = hermet::Ai::binding("AI");
//! fn call(ctx: hermet::context::LoggedInApiGet) { let _ = ctx.ai(AI); }
//! ```
//!
//! ```compile_fail,E0614
//! // There is no way from it to what a POST has
//! fn deps(ctx: &hermet::context::LoggedInApiGet) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // The answer of a GET API at shared(…) is cached for everyone: its handler cannot reach the session
//! fn session(ctx: hermet::context::SharedApiGet) { let _ = ctx.session(); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor a cookie
//! fn cookie(ctx: hermet::context::SharedApiGet) { let _ = ctx.cookie("cart"); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor the query
//! fn query(ctx: hermet::context::SharedApiGet) { let _ = ctx.query(); }
//! ```
//!
//! ```compile_fail,E0599
//! // At bundled(…) there is no shared data either
//! fn shared(ctx: hermet::context::BundledApiGet) { let _ = ctx.shared(); }
//! ```
//!
//! ```compile_fail,E0599
//! // A WebSocket route's function cannot end a session
//! fn call(ctx: hermet::context::WebSocket) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor purge the shared cache
//! fn call(ctx: hermet::context::WebSocket) { let _ = ctx.purge(&[]); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor send an email
//! const MAIL: hermet::Email = hermet::Email::binding("MAIL");
//! fn call(ctx: hermet::context::WebSocket) { let _ = ctx.email(MAIL); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor send to a queue
//! const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
//! fn call(ctx: hermet::context::WebSocket) { let _ = ctx.queue(JOBS); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor call a model of Workers AI
//! const AI: hermet::Ai = hermet::Ai::binding("AI");
//! fn call(ctx: hermet::context::WebSocket) { let _ = ctx.ai(AI); }
//! ```
//!
//! ```compile_fail,E0614
//! // There is no way from it to what a POST has
//! fn deps(ctx: &hermet::context::WebSocket) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // A form that reads no language has none
//! fn locale(ctx: hermet::context::Form) { let _ = ctx.locale(); }
//! ```
//!
//! ```compile_fail,E0593
//! // A form, a GET API for a logged-in user and a WebSocket route take their context, not the arguments of before
//! async fn receive(_deps: hermet::Deps, _session: Option<hermet::Session>, _form: hermet::FormData) -> Result<hermet::Redirect, hermet::Reject> { Err(hermet::Reject::BadRequest) }
//! let _ = hermet::Form::at("/contact", receive);
//! ```
//!
//! ```compile_fail,E0593
//! async fn export(_deps: hermet::Deps, _session: hermet::Session, _params: hermet::RouteParams) -> Result<Option<hermet::File>, hermet::Reject> { Ok(None) }
//! let _ = hermet::Api::get(hermet::logged_in("/export"), export);
//! ```
//!
//! ```compile_fail,E0593
//! const CHAT: hermet::WebSocketRoute<String, String, String> = hermet::WebSocketRoute::new("chat");
//! async fn room(_deps: hermet::Deps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> Result<hermet::Room, hermet::Reject> { Ok(hermet::Room::named("lobby")) }
//! let _ = hermet::websocket_route!(CHAT, "/ws", room);
//! ```
//!
//! ```compile_fail,E0599
//! // The sender of a webhook is not a user: there is no session, and no control of one
//! fn call(ctx: hermet::context::Webhook) { let _ = ctx.session(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::Webhook) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor a cookie
//! fn call(ctx: hermet::context::Webhook) { let _ = ctx.cookie("cart"); }
//! ```
//!
//! ```compile_fail,E0599
//! // A webhook purges now (`ctx.purge`); only the scheduled job records what to purge
//! fn call(ctx: hermet::context::Webhook) { let _ = ctx.purge_later(&[]); }
//! ```
//!
//! ```compile_fail,E0614
//! // There is no way from it to what a form or a POST API has
//! fn deps(ctx: &hermet::context::Webhook) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor is a program that calls an API: no session, no control of one, no cookie
//! fn call(ctx: hermet::context::ProgramApi) { let _ = ctx.session(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::ProgramApi) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::ProgramApi) { let _ = ctx.cookie("cart"); }
//! ```
//!
//! ```compile_fail,E0599
//! // Whoever asks is not let in yet while the token is checked: nothing is sent from there
//! fn call(ctx: hermet::context::CallerCheck) { let _ = ctx.queue("JOBS"); }
//! ```
//!
//! ```compile_fail,E0599
//! // Nobody is logged in where a message of a queue is handled
//! fn call(ctx: hermet::context::Queue) { let _ = ctx.session(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::Queue) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::Queue) { let _ = ctx.cookie("cart"); }
//! ```
//!
//! ```compile_fail,E0599
//! // As a webhook, a consumer purges now
//! fn call(ctx: hermet::context::Queue) { let _ = ctx.purge_later(&[]); }
//! ```
//!
//! ```compile_fail,E0614
//! fn deps(ctx: &hermet::context::Queue) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // Whoever sent an email is not a user of the site: no session, no control of one, no cookie
//! fn call(ctx: hermet::context::IncomingEmail) { let _ = ctx.session(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::IncomingEmail) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::IncomingEmail) { let _ = ctx.cookie("cart"); }
//! ```
//!
//! ```compile_fail,E0599
//! // The sender's address on an email proves nothing: a message ends nobody's sessions
//! fn call(ctx: hermet::context::IncomingEmail, user: hermet::User) { let _ = ctx.revoke_user(&user); }
//! ```
//!
//! ```compile_fail,E0599
//! // As a webhook, it purges now
//! fn call(ctx: hermet::context::IncomingEmail) { let _ = ctx.purge_later(&[]); }
//! ```
//!
//! ```compile_fail,E0614
//! fn deps(ctx: &hermet::context::IncomingEmail) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // The scheduled job records what to purge (`ctx.purge_later`), and the same run purges it after the job
//! fn call(ctx: hermet::context::Cron) { let _ = ctx.purge(&[]); }
//! ```
//!
//! ```compile_fail,E0599
//! // The scheduled job ends no session
//! fn call(ctx: hermet::context::Cron) { let _ = ctx.sessions(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::Cron, user: hermet::User) { let _ = ctx.revoke_user(&user); }
//! ```
//!
//! ```compile_fail,E0614
//! fn deps(ctx: &hermet::context::Cron) { let _: &hermet::Deps = &**ctx; }
//! ```
//!
//! ```compile_fail,E0599
//! // A room's callback runs in the room's object: it has no bindings, and cannot purge
//! fn call(ctx: hermet::context::Room<String>) { let _ = ctx.bindings(); }
//! ```
//!
//! ```compile_fail,E0599
//! fn call(ctx: hermet::context::Room<String>) { let _ = ctx.purge(&[]); }
//! ```
//!
//! ```compile_fail,E0599
//! // `ctx.room(route, name)` is a room a handler sends to. In a room's callback, the room's own name is `ctx.room_name()`
//! fn call(ctx: hermet::context::Room<String>) { let _ = ctx.room(); }
//! ```
//!
//! ```compile_fail,E0308
//! // A room sends the type its route declares, and no other
//! async fn call(ctx: hermet::context::Room<String>) { let _ = ctx.send_to_room(&1u32).await; }
//! ```
//!
//! ```compile_fail,E0308
//! // A consumer takes its context first, then the message
//! async fn run(_job: u32, _ctx: hermet::context::Queue) -> Result<(), hermet::Retry> { Ok(()) }
//! const RUN: hermet::Consumer<u32> = hermet::Consumer::of("RUN", "jobs");
//! fn add(app: hermet::App) -> hermet::App { app.consumer(RUN, run) }
//! ```
//!
//! ```compile_fail,E0308
//! async fn run(_job: u32, _ctx: hermet::context::Queue) -> Result<(), hermet::Retry> { Ok(()) }
//! const RUN: hermet::Consumer<u32> = hermet::Consumer::of("RUN", "jobs");
//! fn add(app: hermet::App) -> hermet::App { app.consumer_concurrent(RUN, 6, run) }
//! ```
//!
//! ```compile_fail,E0599
//! // Nor purge the shared cache
//! fn purge(ctx: hermet::context::ServerIsland) { let _ = ctx.purge(&[]); }
//! ```
//!
//! ```compile_fail,E0277
//! // A page's load takes a context, not `Shared` and `RouteParams`
//! # struct View; hermet::template!(View, "testdata/context/Plain.html");
//! async fn load(_shared: hermet::Shared, _params: hermet::RouteParams) -> hermet::Result<Option<View>> { Ok(None) }
//! let _ = hermet::Page::at("/", load);
//! ```
//!
//! ```compile_fail,E0593
//! // And so does the load of a `PageBody`
//! async fn load(_shared: hermet::Shared, _params: hermet::RouteParams) -> hermet::Result<Option<u8>> { Ok(None) }
//! let _ = hermet::PageBody::new(load);
//! ```
//!
//! ```compile_fail,E0631
//! // What reads the shared data is not a bundled page
//! async fn load(_ctx: hermet::context::Page) -> hermet::Result<Option<u8>> { Ok(None) }
//! let _ = hermet::PageBody::bundled(load);
//! ```
//!
//! ```compile_fail,E0603
//! // What the contexts of a GET hold is Hermet's own
//! fn deps(_deps: hermet::GetDeps) {}
//! ```
//!
//! ```compile_fail,E0451
//! // A context is made by Hermet, not by the site
//! fn make(params: hermet::RouteParams) -> hermet::context::BundledPage { hermet::context::BundledPage { params } }
//! ```
//!
//! What each has:
//!
//! ```
//! use hermet::{context, Member, Query, RouteParams, Session, Shared, Url};
//!
//! fn page(ctx: context::Page) {
//!     let _: (&RouteParams, &Shared) = (ctx.params(), ctx.shared());
//! }
//! fn bundled(ctx: context::BundledPage) {
//!     let _: &RouteParams = ctx.params();
//! }
//! fn member_page(ctx: context::MemberPage) {
//!     let _: (&RouteParams, &Shared, Member) = (ctx.params(), ctx.shared(), ctx.member());
//! }
//! fn bundled_member(ctx: context::BundledMemberPage) {
//!     let _: (&RouteParams, Member) = (ctx.params(), ctx.member());
//! }
//! fn island(ctx: context::ServerIsland) {
//!     let _ = ctx.bindings();
//!     let _: (Option<&Session>, &RouteParams, &Shared, Option<String>, Option<&Url>) =
//!         (ctx.session(), ctx.params(), ctx.shared(), ctx.cookie("cart"), ctx.login_url());
//! }
//! fn island_with_query(ctx: context::ServerIslandWithQuery) {
//!     let _: (&Query, Option<&Session>) = (ctx.query(), ctx.session());
//! }
//! fn api_get(ctx: context::ApiGet) {
//!     let _ = ctx.bindings();
//!     let _: (Option<&Session>, &Query, &Shared, Option<String>) = (ctx.session(), ctx.query(), ctx.shared(), ctx.cookie("cart"));
//! }
//! async fn api_post(ctx: context::ApiPost) {
//!     let _ = (ctx.bindings(), ctx.sessions(), ctx.purge(&[]).await);
//!     let _: (Option<&Session>, &Shared, Option<String>) = (ctx.session(), ctx.shared(), ctx.cookie("cart"));
//! }
//! async fn form(ctx: context::Form) {
//!     let _ = (ctx.bindings(), ctx.sessions(), ctx.purge(&[]).await);
//!     let _: (Option<&Session>, &Shared, Option<String>) = (ctx.session(), ctx.shared(), ctx.cookie("cart"));
//! }
//! async fn logged_in_post(ctx: context::LoggedInApiPost) {
//!     let _ = (ctx.bindings(), ctx.sessions(), ctx.purge(&[]).await);
//!     let _: (&Session, &Shared, Option<String>) = (ctx.session(), ctx.shared(), ctx.cookie("cart"));
//! }
//! fn logged_in(ctx: context::LoggedInApiGet) {
//!     let _ = (ctx.bindings(), ctx.query().get("month"));
//!     // A guest is answered before the handler: there is always a session
//!     let _: (&Session, &RouteParams, &Shared, Option<String>) = (ctx.session(), ctx.params(), ctx.shared(), ctx.cookie("cart"));
//! }
//! fn websocket(ctx: context::WebSocket) {
//!     let _ = ctx.bindings();
//!     let _: (Option<&Session>, &RouteParams, &Shared, Option<String>) = (ctx.session(), ctx.params(), ctx.shared(), ctx.cookie("cart"));
//! }
//!
//! const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
//! const MAIL: hermet::Email = hermet::Email::binding("MAIL");
//! const AI: hermet::Ai = hermet::Ai::binding("AI");
//! const DB: hermet::D1 = hermet::D1::binding("DB");
//! const NOTICES: hermet::Kv = hermet::Kv::binding("NOTICES");
//! const CHAT: hermet::WebSocketRoute<String, String, String> = hermet::WebSocketRoute::new("chat");
//! async fn webhook(ctx: context::Webhook, user: hermet::User) {
//!     let _: &Shared = ctx.shared();
//!     let _ = (ctx.bindings(), ctx.email(MAIL), ctx.queue(JOBS), ctx.ai(AI), ctx.room(CHAT, "lobby"));
//!     let _ = (ctx.purge(&[]).await, ctx.revoke_user(&user).await, ctx.revoke_user_with_disconnect(&user, None).await);
//! }
//! async fn queue(ctx: context::Queue, user: hermet::User) {
//!     let _: &Shared = ctx.shared();
//!     let _ = (ctx.bindings(), ctx.email(MAIL), ctx.queue(JOBS), ctx.ai(AI), ctx.room(CHAT, "lobby"));
//!     let _ = (ctx.purge(&[]).await, ctx.revoke_user(&user).await, ctx.revoke_user_with_disconnect(&user, None).await);
//! }
//! const BRAKE: hermet::RateLimit = hermet::RateLimit::binding("BRAKE");
//! async fn incoming_email(ctx: context::IncomingEmail) {
//!     let _: &Shared = ctx.shared();
//!     let _ = (ctx.bindings(), ctx.email(MAIL), ctx.queue(JOBS), ctx.room(CHAT, "lobby"), ctx.purge(&[]).await);
//!     let _ = (ctx.limit(BRAKE, "a@example.com").await, ctx.limit_exact(hermet::Limit::exact(DB, 10, hermet::Per::Hour), "a@example.com").await);
//! }
//! async fn cron(ctx: context::Cron) {
//!     let _ = (ctx.shared_d1(DB), ctx.shared_kv(NOTICES), ctx.bindings());
//!     let _ = (ctx.email(MAIL), ctx.queue(JOBS), ctx.ai(AI), ctx.room(CHAT, "lobby"), ctx.purge_later(&[]).await);
//! }
//! async fn room(ctx: context::Room<String>) {
//!     let _: (&str, &str) = (ctx.route_id(), ctx.room_name());
//!     let _ = (ctx.storage(), ctx.send_to_room(&"hello".to_string()).await);
//! }
//!
//! // A method of the same name is written the same way on every context
//! fn find(_shared: &Shared, _id: &str) {}
//! fn everywhere(page: context::Page, member: context::MemberPage, island: context::ServerIsland, get: context::ApiGet, post: context::ApiPost, form: context::Form, logged_in: context::LoggedInApiGet, shared: context::SharedApiGet, websocket: context::WebSocket, webhook: context::Webhook, queue: context::Queue) {
//!     find(page.shared(), "1");
//!     find(member.shared(), "1");
//!     find(island.shared(), "1");
//!     find(get.shared(), "1");
//!     find(post.shared(), "1");
//!     find(form.shared(), "1");
//!     find(logged_in.shared(), "1");
//!     find(shared.shared(), "1");
//!     find(websocket.shared(), "1");
//!     find(webhook.shared(), "1");
//!     find(queue.shared(), "1");
//! }
//! ```

use crate::locale::SiteLocale;
#[cfg(feature = "locales")]
use crate::Locale;
use crate::{Bindings, GetDeps, Member, NoLocale, Query, RouteParams, Session, Shared, Url};

/// What a page's `load` receives, on a page that is the same for everyone and reads the data shared outside the deploy
/// (`Shared`: D1, KV, R2, read only). Such a page cannot be `.until_deploy()`: what it reads changes without a deploy.
///
/// It has no session, no cookie and no query: the page's HTML is shared by every visitor. What is per visitor is
/// rendered in a Server Island.
pub struct Page<L: SiteLocale = NoLocale> {
    pub(crate) params: RouteParams,
    pub(crate) shared: Shared,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) here: L::Here,
}

#[cfg(feature = "locales")]
impl<L: Locale> Page<L> {
    /// The language this copy of the page is rendered in: the language of its path (`/ja/about` is `Lang::Ja`), the
    /// default language for a path without a prefix.
    pub fn locale(&self) -> L {
        self.here.locale
    }

    /// This page, in this language (`/ja/articles/1`): the path it was asked for.
    pub fn url(&self) -> &Url {
        &self.here.url
    }

    /// The languages this page is available in, from the site's own data (`&[Lang::En, Lang::Ja]`), for a page the Worker
    /// renders on request. With a public origin (`Config::public_origin`), Hermet writes the URL of each at the end of the
    /// page's `<head>` (`<link rel="alternate" hreflang="ja" href="…">`), and the default language's as `x-default` when
    /// it is among them, as it does for a page generated in more than one language.
    ///
    /// - Give the page's own language too. The order does not matter: the links are in the order of the enum.
    /// - One language alone writes no link. A page whose `load` does not call this has none.
    /// - The last call wins. A `load` that returns `None` (a 404) writes none.
    /// - An empty list, a language given twice, a list without the page's own language, and a language the page is not in
    ///   (`.only_in(…)`) write no link at all, and the log says why. The page is served as it is. So does a path that
    ///   starts with a language's prefix after its own (`/ja/ja` of the route `/{slug}`), which [`Locale::path`] refuses:
    ///   `/ja` is the Japanese top page, not this page in the default language.
    /// - The URLs differ only in the language's prefix (`/articles/apple`, `/ja/articles/apple`). For a page whose path
    ///   is another one in another language, write the links in the template: Hermet then adds none.
    ///
    /// **The site purges the page itself when a translation is added or removed.** The links are in the cached HTML of
    /// each language, and nothing here purges it: give [`Locale::purges`] of the page to `ctx.purge`, for the page in every
    /// language. A page generated at build time names the languages it was generated in, whatever is given here.
    pub fn set_available_languages(&self, languages: &[L]) {
        self.here.set_available(languages);
    }
}

impl<L: SiteLocale> Page<L> {
    /// The values of the route's `{name}` parts (`params.require("id")?` for `/articles/{id}`).
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The data shared outside the deploy (D1, KV, R2), read only.
    pub fn shared(&self) -> &Shared {
        &self.shared
    }
}

/// What a page's `load` receives, on a page that is the same for everyone and uses only what is in the Worker (its
/// code, its templates, its bundled files). It reads no store at a request, so it can be cached until the next deploy
/// (`.until_deploy()`) or generated at build time (`.prerender()`).
pub struct BundledPage<L: SiteLocale = NoLocale> {
    pub(crate) params: RouteParams,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) here: L::Here,
}

#[cfg(feature = "locales")]
impl<L: Locale> BundledPage<L> {
    /// The language this copy of the page is rendered in: the language of its path (`/ja/about` is `Lang::Ja`), the
    /// default language for a path without a prefix.
    pub fn locale(&self) -> L {
        self.here.locale
    }

    /// This page, in this language (`/ja/articles/1`): the path it was asked for.
    pub fn url(&self) -> &Url {
        &self.here.url
    }

    /// The languages this page is available in, from the site's own data (`&[Lang::En, Lang::Ja]`), for a page the Worker
    /// renders on request. With a public origin (`Config::public_origin`), Hermet writes the URL of each at the end of the
    /// page's `<head>` (`<link rel="alternate" hreflang="ja" href="…">`), and the default language's as `x-default` when
    /// it is among them, as it does for a page generated in more than one language.
    ///
    /// - Give the page's own language too. The order does not matter: the links are in the order of the enum.
    /// - One language alone writes no link. A page whose `load` does not call this has none.
    /// - The last call wins. A `load` that returns `None` (a 404) writes none.
    /// - An empty list, a language given twice, a list without the page's own language, and a language the page is not in
    ///   (`.only_in(…)`) write no link at all, and the log says why. The page is served as it is. So does a path that
    ///   starts with a language's prefix after its own (`/ja/ja` of the route `/{slug}`), which [`Locale::path`] refuses:
    ///   `/ja` is the Japanese top page, not this page in the default language.
    /// - The URLs differ only in the language's prefix (`/articles/apple`, `/ja/articles/apple`). For a page whose path
    ///   is another one in another language, write the links in the template: Hermet then adds none.
    ///
    /// **The site purges the page itself when a translation is added or removed.** The links are in the cached HTML of
    /// each language, and nothing here purges it: give [`Locale::purges`] of the page to `ctx.purge`, for the page in every
    /// language. A page generated at build time names the languages it was generated in, whatever is given here.
    pub fn set_available_languages(&self, languages: &[L]) {
        self.here.set_available(languages);
    }
}

impl<L: SiteLocale> BundledPage<L> {
    /// The values of the route's `{name}` parts (`params.require("slug")?` for `/docs/{slug}`).
    pub fn params(&self) -> &RouteParams {
        &self.params
    }
}

/// What a page's `load` receives, on a page rendered once per member type (`.only_for(…)` in the manifest) that reads
/// the data shared outside the deploy.
pub struct MemberPage<L: SiteLocale = NoLocale> {
    pub(crate) params: RouteParams,
    pub(crate) shared: Shared,
    pub(crate) member: Member,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) here: L::Here,
}

#[cfg(feature = "locales")]
impl<L: Locale> MemberPage<L> {
    /// The language this copy of the page is rendered in: the language of its path (`/ja/about` is `Lang::Ja`), the
    /// default language for a path without a prefix.
    pub fn locale(&self) -> L {
        self.here.locale
    }

    /// This page, in this language (`/ja/articles/1`): the path it was asked for.
    pub fn url(&self) -> &Url {
        &self.here.url
    }
}

impl<L: SiteLocale> MemberPage<L> {
    /// The values of the route's `{name}` parts.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The data shared outside the deploy (D1, KV, R2), read only.
    pub fn shared(&self) -> &Shared {
        &self.shared
    }

    /// The member type this copy of the page is rendered for. Every visitor of that type gets the same HTML.
    pub fn member(&self) -> Member {
        self.member
    }
}

/// What a page's `load` receives, on a page rendered once per member type (`.only_for(…)`) that uses only what is in
/// the Worker.
pub struct BundledMemberPage<L: SiteLocale = NoLocale> {
    pub(crate) params: RouteParams,
    pub(crate) member: Member,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) here: L::Here,
}

#[cfg(feature = "locales")]
impl<L: Locale> BundledMemberPage<L> {
    /// The language this copy of the page is rendered in: the language of its path (`/ja/about` is `Lang::Ja`), the
    /// default language for a path without a prefix.
    pub fn locale(&self) -> L {
        self.here.locale
    }

    /// This page, in this language (`/ja/articles/1`): the path it was asked for.
    pub fn url(&self) -> &Url {
        &self.here.url
    }
}

impl<L: SiteLocale> BundledMemberPage<L> {
    /// The values of the route's `{name}` parts.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The member type this copy of the page is rendered for. Every visitor of that type gets the same HTML.
    pub fn member(&self) -> Member {
        self.member
    }
}

/// What a Server Island's render function receives: `pub async fn cart(ctx: context::ServerIsland) -> Result<CartView>`.
///
/// An Island runs in the Gate for each request, so it has the visitor's session and cookies. It is a GET: it can read
/// and write the site's data, and it cannot end a session or purge the shared cache, since a GET arrives when someone
/// merely follows a link (the session cookie is `SameSite=Lax`).
///
/// On a site with languages, `context::ServerIsland<Lang>` also has the language of the page it is on
/// ([`ServerIsland::locale`]).
pub struct ServerIsland<L: SiteLocale = NoLocale> {
    pub(crate) deps: GetDeps,
    pub(crate) session: Option<Session>,
    pub(crate) params: RouteParams,
    /// Made on the first call of `shared()`, and kept for the rest of this Island's call: one per call of a render
    /// function, never shared between requests. An Island that does not read it does not make it.
    pub(crate) shared: std::cell::OnceCell<Shared>,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) locale: L::Current,
}

impl<L: SiteLocale> ServerIsland<L> {
    pub(crate) fn new(
        deps: GetDeps,
        session: Option<Session>,
        params: RouteParams,
        lang: crate::locale::IslandLang,
    ) -> Self {
        ServerIsland {
            deps,
            session,
            params,
            shared: std::cell::OnceCell::new(),
            locale: L::current(lang),
        }
    }

    /// The visitor's session, or `None` for a guest: who they are (`session.user`) and their member type
    /// (`session.member`).
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The person Cloudflare Access let in to this page ([`crate::Page::cloudflare_access`]), or to the form that shows
    /// this page again for input that was not accepted ([`crate::cloudflare_access`]).
    ///
    /// `None` on a page without `cloudflare_access`, whoever asks: the same Island can be on both, and a token of Access
    /// that no application of the page has checked says nothing.
    pub fn identity(&self) -> Option<&crate::AccessIdentity> {
        self.deps.identity()
    }

    /// The values of the `{name}` parts of the page's route.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. The same `&Shared` as a page's `ctx.shared()`: made on the first
    /// call, and the same value on every later call in this Island.
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// A cookie of the request (a cart, and the like). Who the visitor is comes from [`ServerIsland::session`].
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.deps.cookie(name)
    }

    /// Where to send the visitor to log in, with this page's path and query in `?next=`. `None` without
    /// `App::guest_redirect`, and on the login page itself.
    pub fn login_url(&self) -> Option<&Url> {
        self.deps.login_url()
    }
}

#[cfg(feature = "locales")]
impl<L: Locale> ServerIsland<L> {
    /// The language of the page this Island is on: the language of its path (`/ja/cart` is `Lang::Ja`), the default
    /// language for a path without a prefix, and for a page marked `.unlocalized()`.
    pub fn locale(&self) -> L {
        self.locale
    }
}

/// What the render function of an Island registered `with query(…)` receives: what [`ServerIsland`] has, and the names
/// of the page's query it declared ([`ServerIslandWithQuery::query`]).
pub struct ServerIslandWithQuery<L: SiteLocale = NoLocale> {
    pub(crate) island: ServerIsland<L>,
    pub(crate) query: Query,
}

impl<L: SiteLocale> ServerIslandWithQuery<L> {
    /// The names of the page's query this Island declared (`with query("sort", "page")`), and no others. A pair that is
    /// broken or too long is not there.
    pub fn query(&self) -> &Query {
        &self.query
    }
}

/// The methods of [`ServerIsland`]: `ctx.session()`, `ctx.params()`, and, on a site with languages, `ctx.locale()`.
impl<L: SiteLocale> std::ops::Deref for ServerIslandWithQuery<L> {
    type Target = ServerIsland<L>;
    fn deref(&self) -> &ServerIsland<L> {
        &self.island
    }
}

/// What the handler of a form receives ([`crate::Form::at`]), beside the form's values ([`crate::FormData`]). The methods
/// of [`Deps`](crate::Deps) are on it (`ctx.bindings()`, `ctx.sessions()`, `ctx.purge(…)`), and so is the visitor's
/// session ([`Form::session`]).
///
/// On a site with languages, a handler that takes `context::Form<Lang>` also has the language of the page the form was
/// sent from ([`Form::locale`]), and the page to show for input that was not accepted, in the form's language
/// ([`Form::invalid_page`]). One that takes `context::Form` reads no language.
///
/// The language is the value of the field `hermet-lang` that `{hermet:lang-field}` writes in the form. The Gate takes
/// that field out of the values, and refuses with 400, without calling the handler, a form whose field is missing,
/// empty, sent twice, or not the tag of one of the site's languages as Hermet writes it. A visitor can still send any
/// of the site's languages: the language is for what the answer shows (the words, the page to send them to), and not
/// for who may do what, nor for a price or another decision of the site.
pub struct Form<L: SiteLocale = NoLocale> {
    pub(crate) deps: crate::Deps,
    session: Option<Session>,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) locale: L::Current,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl<L: SiteLocale> Form<L> {
    pub(crate) fn new(deps: crate::Deps, session: Option<Session>, locale: L::Current) -> Self {
        Form {
            deps,
            session,
            locale,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The visitor's session, or `None` for a guest, as it was when the form arrived.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }
}

/// The methods of [`Deps`](crate::Deps): `ctx.bindings()`, `ctx.sessions()`, `ctx.purge(…)`, and the others.
impl<L: SiteLocale> std::ops::Deref for Form<L> {
    type Target = crate::Deps;
    fn deref(&self) -> &crate::Deps {
        &self.deps
    }
}

#[cfg(feature = "locales")]
impl<L: Locale> Form<L> {
    /// The language of the page the form was sent from: one of the site's languages, as the form's field says it.
    /// For what the answer shows (the words of a message, the page to send the visitor to). The visitor can change the
    /// field: it is not for who may do what, nor for a price or another decision of the site.
    pub fn locale(&self) -> L {
        self.locale
    }

    /// The page to show for input that was not accepted (`Err(Reject::Invalid(ctx.invalid_page(&view)))`), written in
    /// the form's language: `{hermet:lang}`, `{hermet:dir}` and `{hermet:lang-field}` write it, and its Server Islands
    /// run in it (`context::ServerIsland<Lang>` has it as its `locale()`). As [`crate::InvalidPage::of`] otherwise.
    ///
    /// An Island of another language type than the site's makes the answer 500, before any Island runs, with the
    /// reason in the log: the compiler does not compare them (the template is written apart from the site's type).
    pub fn invalid_page<U: crate::Template + crate::DocumentTemplate>(
        &self,
        document: &U,
    ) -> crate::InvalidPage {
        crate::InvalidPage::of_in(self.locale, document)
    }

    /// As [`Form::invalid_page`], for a view put in the site's layout: `layout` receives the view as a
    /// [`crate::PageMain`] and returns the whole document, as [`crate::InvalidPage::in_layout`] does.
    pub fn invalid_page_in_layout<V, U, M>(&self, view: V, layout: M) -> crate::InvalidPage
    where
        V: crate::Template,
        U: crate::Template + crate::DocumentTemplate,
        M: FnOnce(crate::PageMain<V>) -> U,
    {
        crate::InvalidPage::in_layout_in(self.locale, view, layout)
    }
}

/// What the handler of a form at [`crate::cloudflare_access`] receives, beside the form's values ([`crate::FormData`]).
///
/// As [`Form`], with the person Cloudflare Access let in, in place of the session. There is no `session()`: a session of
/// the site plays no part here. On a site with languages, `context::AccessForm<Lang>` has the language as `Form<Lang>` has.
pub struct AccessForm<L: SiteLocale = NoLocale> {
    deps: crate::Deps,
    identity: std::rc::Rc<crate::AccessIdentity>,
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    locale: L::Current,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl<L: SiteLocale> AccessForm<L> {
    pub(crate) fn new(
        deps: crate::Deps,
        identity: std::rc::Rc<crate::AccessIdentity>,
        locale: L::Current,
    ) -> Self {
        AccessForm {
            deps,
            identity,
            locale,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The person Cloudflare Access let in for this request. Always there: the Gate answers anyone else 403 without
    /// calling the handler.
    pub fn identity(&self) -> &crate::AccessIdentity {
        &self.identity
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }
}

/// The methods of [`Deps`](crate::Deps): `ctx.bindings()`, `ctx.purge(…)`, and the others. `ctx.sessions()` is about the
/// site's own sessions, such as `revoke_user` for a member; it says nothing of the person here.
impl<L: SiteLocale> std::ops::Deref for AccessForm<L> {
    type Target = crate::Deps;
    fn deref(&self) -> &crate::Deps {
        &self.deps
    }
}

#[cfg(feature = "locales")]
impl<L: Locale> AccessForm<L> {
    /// The language of the page the form was sent from, as [`Form::locale`].
    pub fn locale(&self) -> L {
        self.locale
    }

    /// The page to show for input that was not accepted, in the form's language, as [`Form::invalid_page`]. Its Server
    /// Islands have the person of this form (`ctx.identity()`).
    pub fn invalid_page<U: crate::Template + crate::DocumentTemplate>(
        &self,
        document: &U,
    ) -> crate::InvalidPage {
        crate::InvalidPage::of_in(self.locale, document)
    }

    /// As [`AccessForm::invalid_page`], for a view put in the site's layout, as [`Form::invalid_page_in_layout`].
    pub fn invalid_page_in_layout<V, U, M>(&self, view: V, layout: M) -> crate::InvalidPage
    where
        V: crate::Template,
        U: crate::Template + crate::DocumentTemplate,
        M: FnOnce(crate::PageMain<V>) -> U,
    {
        crate::InvalidPage::in_layout_in(self.locale, view, layout)
    }
}

/// What the handler of a GET API receives ([`crate::Api::get`]).
///
/// It can read and write the site's data, and it cannot start or end a session, purge the shared cache, or send an email
/// or a message to a queue: a GET arrives when someone merely follows a link (the session cookie is `SameSite=Lax`), and
/// from prefetching. What needs the visitor's intent goes in a form or [`crate::Api::post`].
pub struct ApiGet {
    deps: GetDeps,
    session: Option<Session>,
    query: Query,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl ApiGet {
    pub(crate) fn new(deps: GetDeps, session: Option<Session>, query: Query) -> Self {
        ApiGet {
            deps,
            session,
            query,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The visitor's session, or `None` for a guest: who they are (`session.user`) and their member type
    /// (`session.member`).
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The query of the request: `ctx.query().get("slug")` for `/api/favorites?slug=kenpo`.
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// A cookie of the request (a cart, and the like). Who the visitor is comes from [`ApiGet::session`].
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.deps.cookie(name)
    }
}

/// What the handler of a GET API at [`crate::shared`] receives. The answer is cached for everyone, so it has no session,
/// no cookie and no query.
pub struct SharedApiGet {
    pub(crate) params: RouteParams,
    pub(crate) shared: Shared,
}

impl SharedApiGet {
    /// The values of the route's `{name}` parts.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The data shared outside the deploy (D1, KV, R2), read only.
    pub fn shared(&self) -> &Shared {
        &self.shared
    }
}

/// What the handler of a GET API at [`crate::bundled`] receives: only what is in the Worker can be read.
pub struct BundledApiGet {
    pub(crate) params: RouteParams,
}

impl BundledApiGet {
    /// The values of the route's `{name}` parts.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }
}

/// What the handler of a POST API receives ([`crate::Api::post`]), beside the body ([`crate::ApiBody`]). The methods of
/// [`Deps`](crate::Deps) are on it (`ctx.bindings()`, `ctx.sessions()`, `ctx.purge(…)`).
pub struct ApiPost {
    deps: crate::Deps,
    session: Option<Session>,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl ApiPost {
    pub(crate) fn new(deps: crate::Deps, session: Option<Session>) -> Self {
        ApiPost {
            deps,
            session,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The visitor's session, or `None` for a guest, as it was when the request arrived.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }
}

/// The methods of [`Deps`](crate::Deps): `ctx.bindings()`, `ctx.sessions()`, `ctx.purge(…)`, and the others.
impl std::ops::Deref for ApiPost {
    type Target = crate::Deps;
    fn deref(&self) -> &crate::Deps {
        &self.deps
    }
}

/// What the handler of a POST API at [`crate::logged_in`] or [`crate::only_for`] receives, beside the body
/// ([`crate::ApiBody`]). As [`ApiPost`], with a session that is always there: a guest never reaches the handler.
pub struct LoggedInApiPost {
    deps: crate::Deps,
    session: Session,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl LoggedInApiPost {
    pub(crate) fn new(deps: crate::Deps, session: Session) -> Self {
        LoggedInApiPost {
            deps,
            session,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The visitor's session, as it was when the request arrived. A `&Session`, and not an `Option`: the Gate answers a guest
    /// 401 without calling the handler.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }
}

/// The methods of [`Deps`](crate::Deps): `ctx.bindings()`, `ctx.sessions()`, `ctx.purge(…)`, and the others.
impl std::ops::Deref for LoggedInApiPost {
    type Target = crate::Deps;
    fn deref(&self) -> &crate::Deps {
        &self.deps
    }
}

/// What the handler of a POST API at [`crate::cloudflare_access`] receives, beside the body ([`crate::ApiBody`]). As
/// [`LoggedInApiPost`], with the person Cloudflare Access let in, in place of the session. There is no `session()`: a
/// session of the site plays no part here.
pub struct AccessApiPost {
    deps: crate::Deps,
    identity: std::rc::Rc<crate::AccessIdentity>,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl AccessApiPost {
    pub(crate) fn new(deps: crate::Deps, identity: std::rc::Rc<crate::AccessIdentity>) -> Self {
        AccessApiPost {
            deps,
            identity,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The person Cloudflare Access let in for this request. Always there: the Gate answers anyone else 403 without
    /// calling the handler.
    pub fn identity(&self) -> &crate::AccessIdentity {
        &self.identity
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }
}

/// The methods of [`Deps`](crate::Deps): `ctx.bindings()`, `ctx.purge(…)`, and the others. `ctx.sessions()` is about the
/// site's own sessions, such as `revoke_user` for a member; it says nothing of the person here.
impl std::ops::Deref for AccessApiPost {
    type Target = crate::Deps;
    fn deref(&self) -> &crate::Deps {
        &self.deps
    }
}

/// What the handler of a GET API at [`crate::logged_in`] or [`crate::only_for`] receives.
///
/// As [`ApiGet`], it can read and write the site's data, and it cannot start or end a session, purge the shared cache, or
/// send an email or a message to a queue. Its session is a `&Session`: a guest never reaches the handler.
pub struct LoggedInApiGet {
    deps: GetDeps,
    session: Session,
    params: RouteParams,
    query: Query,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl LoggedInApiGet {
    pub(crate) fn new(deps: GetDeps, session: Session, params: RouteParams, query: Query) -> Self {
        LoggedInApiGet {
            deps,
            session,
            params,
            query,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The visitor's session: who they are (`session.user`) and their member type (`session.member`). A `&Session`, and not
    /// an `Option`: the Gate answers a guest 401 without calling the handler.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The values the route's pattern took from the path.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The query of the request, as [`ApiGet::query`].
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// A cookie of the request. Who the visitor is comes from [`LoggedInApiGet::session`].
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.deps.cookie(name)
    }
}

/// What the handler of a GET API at [`crate::cloudflare_access`] receives.
///
/// As [`LoggedInApiGet`], with the person Cloudflare Access let in, in place of the session. There is no `session()`: a
/// session of the site plays no part here.
pub struct AccessApiGet {
    deps: GetDeps,
    identity: std::rc::Rc<crate::AccessIdentity>,
    params: RouteParams,
    query: Query,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl AccessApiGet {
    pub(crate) fn new(
        deps: GetDeps,
        identity: std::rc::Rc<crate::AccessIdentity>,
        params: RouteParams,
        query: Query,
    ) -> Self {
        AccessApiGet {
            deps,
            identity,
            params,
            query,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The person Cloudflare Access let in for this request. Always there: the Gate answers anyone else 403 without
    /// calling the handler.
    pub fn identity(&self) -> &crate::AccessIdentity {
        &self.identity
    }

    /// The values the route's pattern took from the path.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The query of the request, as [`ApiGet::query`].
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// A cookie of the request. Who the person is comes from [`AccessApiGet::identity`].
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.deps.cookie(name)
    }
}

/// What the function of a WebSocket route that chooses the room receives ([`crate::websocket_route!`]). It runs in the
/// Gate, for each handshake.
///
/// As [`ApiGet`], it can read and write the site's data, and it cannot start or end a session, purge the shared cache, or
/// send an email or a message to a queue: a handshake is a GET.
pub struct WebSocket {
    deps: GetDeps,
    session: Option<Session>,
    params: RouteParams,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl WebSocket {
    pub(crate) fn new(deps: GetDeps, session: Option<Session>, params: RouteParams) -> Self {
        WebSocket {
            deps,
            session,
            params,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The visitor's session, or `None` for a guest. A route with `.only_for(…)` is not called for a guest.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The values the route's pattern took from the path.
    pub fn params(&self) -> &RouteParams {
        &self.params
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// A cookie of the request. Who the visitor is comes from [`WebSocket::session`].
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.deps.cookie(name)
    }
}

/// What the handler of a webhook receives ([`crate::Webhook::at`]), beside the verified body ([`crate::WebhookBody`]).
///
/// The sender is another service and not a user, so there is no session, no control of one and no cookie. `bindings()`
/// reads and writes the site's D1 and KV, including the ones the pages' `load`s read, with the refusals documented on
/// [`Bindings`]. What a notification writes may end up on pages everyone sees: check its values as for any input, even
/// after its signature passed.
pub struct Webhook {
    deps: crate::Deps,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl Webhook {
    pub(crate) fn new(deps: crate::Deps) -> Self {
        Webhook {
            deps,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// Purges the Shared Renderer cache (same as [`Deps::purge`](crate::Deps::purge)).
    pub async fn purge(
        &self,
        items: &[crate::Purge],
    ) -> Result<crate::PurgeOutcome, crate::Reject> {
        self.deps.purge(items).await
    }

    /// The binding that sends email (same as [`Deps::email`](crate::Deps::email)): a receipt after a payment, say.
    pub fn email(
        &self,
        name: impl crate::BindingName<crate::Email>,
    ) -> crate::Result<worker::SendEmail> {
        self.deps.email(name)
    }

    /// The binding that sends to a queue (same as [`Deps::queue`](crate::Deps::queue)): answer the sender at once and do
    /// the work in a consumer.
    pub fn queue<T>(&self, name: crate::Queue<T>) -> crate::Result<crate::QueueSender<T>> {
        self.deps.queue(name)
    }

    /// The binding that calls a model of Workers AI (same as [`Deps::ai`](crate::Deps::ai)). A call is billed.
    pub fn ai(&self, name: impl crate::BindingName<crate::Ai>) -> crate::Result<worker::Ai> {
        self.deps.ai(name)
    }

    /// A room of a WebSocket route, to send to (same as [`Deps::room`](crate::Deps::room)).
    pub fn room<B: 'static, H: 'static, S: 'static>(
        &self,
        route: crate::WebSocketRoute<B, H, S>,
        room: &str,
    ) -> crate::RoomCall<H> {
        self.deps.room(route, room)
    }

    /// Revokes all of a user's sessions (cancellation, revoked permissions; same as `SessionCtl::revoke_user`).
    pub async fn revoke_user(&self, user: &crate::User) -> Result<(), crate::Reject> {
        self.deps.sessions().revoke_user(user).await
    }

    /// Revokes all of a user's sessions under an operation ID, and answers the state of the closing of their
    /// WebSocket connections (same as `SessionCtl::revoke_user_with_disconnect`).
    pub async fn revoke_user_with_disconnect(
        &self,
        user: &crate::User,
        operation: Option<&crate::OperationId>,
    ) -> Result<crate::Revoked, crate::RevokeError> {
        self.deps
            .sessions()
            .revoke_user_with_disconnect(user, operation)
            .await
    }

    /// Goes on with the closing of an ended session's WebSocket connections (same as
    /// `SessionCtl::retry_session_disconnect`).
    pub async fn retry_session_disconnect(
        &self,
        value: &crate::SessionDisconnect,
    ) -> Result<crate::Closing, crate::Reject> {
        self.deps.sessions().retry_session_disconnect(value).await
    }
}

/// What the handler of an API for programs receives ([`crate::ProgramApi::at`]), beside the body ([`crate::ApiBody`]).
///
/// The caller is a program and not a user of the site, so there is no session, no control of one and no cookie. `C` is
/// what [`Callers::checked`](crate::Callers::checked) found for the token; with the other callers it is `()`, and the type
/// is written `context::ProgramApi`. The rest is what [`Webhook`] has.
pub struct ProgramApi<C = ()> {
    deps: crate::Deps,
    headers: crate::program::ReadHeaders,
    caller: C,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl<C> ProgramApi<C> {
    pub(crate) fn new(deps: crate::Deps, headers: crate::program::ReadHeaders, caller: C) -> Self {
        ProgramApi {
            deps,
            headers,
            caller,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// Who calls: what the function of [`Callers::checked`](crate::Callers::checked) returned for the token.
    pub fn caller(&self) -> &C {
        &self.caller
    }

    /// The value of a request header the route declares ([`crate::ProgramApi::reads_headers`]), and `None` when the request
    /// has no such header. The case of the name does not matter. The program chose the value: check it as any input.
    ///
    /// A header the route does not declare is an error (`Reject::Internal`: 500, with the reason in the log), so that a
    /// name that was forgotten or misspelled in the manifest does not look like a request without the header.
    pub fn header(&self, name: &str) -> Result<Option<&str>, crate::Reject> {
        crate::program::declared_header(&self.headers, name)
            .map_err(|why| crate::Reject::Internal(worker::Error::RustError(why)))
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// Counts this call against a Rate Limiting binding (same as [`Deps::limit`](crate::Deps::limit)).
    pub async fn limit(
        &self,
        name: impl crate::BindingName<crate::RateLimit>,
        key: &str,
    ) -> Result<(), crate::Reject> {
        self.deps.limit(name, key).await
    }

    /// Counts this call against an exact limit (same as [`Deps::limit_exact`](crate::Deps::limit_exact)): a quota per
    /// customer, whichever of their tokens was sent.
    pub async fn limit_exact(&self, exact: crate::Exact, key: &str) -> Result<(), crate::Reject> {
        self.deps.limit_exact(exact, key).await
    }

    /// Purges the Shared Renderer cache (same as [`Deps::purge`](crate::Deps::purge)).
    pub async fn purge(
        &self,
        items: &[crate::Purge],
    ) -> Result<crate::PurgeOutcome, crate::Reject> {
        self.deps.purge(items).await
    }

    /// The binding that sends email (same as [`Deps::email`](crate::Deps::email)).
    pub fn email(
        &self,
        name: impl crate::BindingName<crate::Email>,
    ) -> crate::Result<worker::SendEmail> {
        self.deps.email(name)
    }

    /// The binding that sends to a queue (same as [`Deps::queue`](crate::Deps::queue)): answer 202 at once and do the work
    /// in a consumer.
    pub fn queue<T>(&self, name: crate::Queue<T>) -> crate::Result<crate::QueueSender<T>> {
        self.deps.queue(name)
    }

    /// The binding that calls a model of Workers AI (same as [`Deps::ai`](crate::Deps::ai)). A call is billed.
    pub fn ai(&self, name: impl crate::BindingName<crate::Ai>) -> crate::Result<worker::Ai> {
        self.deps.ai(name)
    }

    /// A room of a WebSocket route, to send to (same as [`Deps::room`](crate::Deps::room)).
    pub fn room<B: 'static, H: 'static, S: 'static>(
        &self,
        route: crate::WebSocketRoute<B, H, S>,
        room: &str,
    ) -> crate::RoomCall<H> {
        self.deps.room(route, room)
    }

    /// Revokes all of a user's sessions (same as `SessionCtl::revoke_user`).
    pub async fn revoke_user(&self, user: &crate::User) -> Result<(), crate::Reject> {
        self.deps.sessions().revoke_user(user).await
    }

    /// Revokes all of a user's sessions under an operation ID, and answers the state of the closing of their
    /// WebSocket connections (same as `SessionCtl::revoke_user_with_disconnect`).
    pub async fn revoke_user_with_disconnect(
        &self,
        user: &crate::User,
        operation: Option<&crate::OperationId>,
    ) -> Result<crate::Revoked, crate::RevokeError> {
        self.deps
            .sessions()
            .revoke_user_with_disconnect(user, operation)
            .await
    }

    /// Goes on with the closing of an ended session's WebSocket connections (same as
    /// `SessionCtl::retry_session_disconnect`).
    pub async fn retry_session_disconnect(
        &self,
        value: &crate::SessionDisconnect,
    ) -> Result<crate::Closing, crate::Reject> {
        self.deps.sessions().retry_session_disconnect(value).await
    }
}

/// What the function of [`Callers::checked`](crate::Callers::checked) receives, beside the token: what it may look the
/// caller up in. Nobody is let in yet, so it cannot purge, send, or read a header or the body.
pub struct CallerCheck {
    bindings: Bindings,
    /// As [`ServerIsland::shared`]: made on the first call, for this request alone
    shared: std::cell::OnceCell<Shared>,
}

impl CallerCheck {
    pub(crate) fn new(bindings: Bindings) -> Self {
        CallerCheck {
            bindings,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.bindings.shared())
    }
}

/// What a queue's consumer receives ([`crate::App::consumer`], [`crate::App::consumer_concurrent`]), beside the message.
///
/// Nobody is logged in where a message is handled, so there is no session, no control of one and no cookie. It has what
/// [`Webhook`] has.
pub struct Queue {
    deps: crate::Deps,
    /// As [`ServerIsland::shared`]: made on the first call, for this message alone
    shared: std::cell::OnceCell<Shared>,
}

impl Queue {
    pub(crate) fn new(deps: crate::Deps) -> Self {
        Queue {
            deps,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// Purges the Shared Renderer cache (same as [`Deps::purge`](crate::Deps::purge)).
    pub async fn purge(
        &self,
        items: &[crate::Purge],
    ) -> Result<crate::PurgeOutcome, crate::Reject> {
        self.deps.purge(items).await
    }

    /// The binding that sends email (same as [`Deps::email`](crate::Deps::email)).
    pub fn email(
        &self,
        name: impl crate::BindingName<crate::Email>,
    ) -> crate::Result<worker::SendEmail> {
        self.deps.email(name)
    }

    /// The binding that sends to a queue (same as [`Deps::queue`](crate::Deps::queue)): a consumer passes the next step on.
    pub fn queue<T>(&self, name: crate::Queue<T>) -> crate::Result<crate::QueueSender<T>> {
        self.deps.queue(name)
    }

    /// The binding that calls a model of Workers AI (same as [`Deps::ai`](crate::Deps::ai)). A call is billed.
    pub fn ai(&self, name: impl crate::BindingName<crate::Ai>) -> crate::Result<worker::Ai> {
        self.deps.ai(name)
    }

    /// A room of a WebSocket route, to send to (same as [`Deps::room`](crate::Deps::room)).
    pub fn room<B: 'static, H: 'static, S: 'static>(
        &self,
        route: crate::WebSocketRoute<B, H, S>,
        room: &str,
    ) -> crate::RoomCall<H> {
        self.deps.room(route, room)
    }

    /// Revokes all of a user's sessions (same as `SessionCtl::revoke_user`).
    pub async fn revoke_user(&self, user: &crate::User) -> Result<(), crate::Reject> {
        self.deps.sessions().revoke_user(user).await
    }

    /// Revokes all of a user's sessions under an operation ID, and answers the state of the closing of their
    /// WebSocket connections (same as `SessionCtl::revoke_user_with_disconnect`).
    pub async fn revoke_user_with_disconnect(
        &self,
        user: &crate::User,
        operation: Option<&crate::OperationId>,
    ) -> Result<crate::Revoked, crate::RevokeError> {
        self.deps
            .sessions()
            .revoke_user_with_disconnect(user, operation)
            .await
    }

    /// Goes on with the closing of an ended session's WebSocket connections, from the value a handler saved in the
    /// message (same as `SessionCtl::retry_session_disconnect`).
    pub async fn retry_session_disconnect(
        &self,
        value: &crate::SessionDisconnect,
    ) -> Result<crate::Closing, crate::Reject> {
        self.deps.sessions().retry_session_disconnect(value).await
    }
}

/// What the handler of incoming email receives ([`crate::App::incoming_email`]), beside the message.
///
/// The sender is not a user of the site, so there is no session, no control of one and no cookie. Anyone can write any
/// sender's address on an email, so it does not end a user's sessions either, which a [`Webhook`] can. The message
/// itself is the argument after it.
pub struct IncomingEmail {
    deps: crate::Deps,
    /// As [`ServerIsland::shared`]: made on the first call, for this message alone
    shared: std::cell::OnceCell<Shared>,
}

impl IncomingEmail {
    pub(crate) fn new(deps: crate::Deps) -> Self {
        IncomingEmail {
            deps,
            shared: std::cell::OnceCell::new(),
        }
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        self.deps.bindings()
    }

    /// The data shared outside the deploy, read only. As [`ServerIsland::shared`].
    pub fn shared(&self) -> &Shared {
        self.shared.get_or_init(|| self.deps.shared())
    }

    /// Counts this message against a Rate Limiting binding (same as [`Deps::limit`](crate::Deps::limit)). With `?`, a
    /// message over the limit is a temporary failure, and its sender's server may send it again later.
    pub async fn limit(
        &self,
        name: impl crate::BindingName<crate::RateLimit>,
        key: &str,
    ) -> Result<(), crate::Reject> {
        self.deps.limit(name, key).await
    }

    /// Counts this message against an exact limit (same as [`Deps::limit_exact`](crate::Deps::limit_exact)). With `?`, as
    /// [`IncomingEmail::limit`].
    pub async fn limit_exact(&self, exact: crate::Exact, key: &str) -> Result<(), crate::Reject> {
        self.deps.limit_exact(exact, key).await
    }

    /// Purges the Shared Renderer cache (same as [`Deps::purge`](crate::Deps::purge)).
    pub async fn purge(
        &self,
        items: &[crate::Purge],
    ) -> Result<crate::PurgeOutcome, crate::Reject> {
        self.deps.purge(items).await
    }

    /// The binding that sends email (same as [`Deps::email`](crate::Deps::email)): a notice to the site's owner, say. An
    /// answer to the message itself is `message.reply(…)`, and it needs no binding.
    pub fn email(
        &self,
        name: impl crate::BindingName<crate::Email>,
    ) -> crate::Result<worker::SendEmail> {
        self.deps.email(name)
    }

    /// The binding that sends to a queue (same as [`Deps::queue`](crate::Deps::queue)): store the message, answer the
    /// sender's server, and do the rest in a consumer. A queue's message holds 128 KB, so send the key of the stored
    /// email and not the email.
    pub fn queue<T>(&self, name: crate::Queue<T>) -> crate::Result<crate::QueueSender<T>> {
        self.deps.queue(name)
    }

    /// The binding that calls a model of Workers AI (same as [`Deps::ai`](crate::Deps::ai)). A call is billed.
    pub fn ai(&self, name: impl crate::BindingName<crate::Ai>) -> crate::Result<worker::Ai> {
        self.deps.ai(name)
    }

    /// A room of a WebSocket route, to send to (same as [`Deps::room`](crate::Deps::room)).
    pub fn room<B: 'static, H: 'static, S: 'static>(
        &self,
        route: crate::WebSocketRoute<B, H, S>,
        room: &str,
    ) -> crate::RoomCall<H> {
        self.deps.room(route, room)
    }
}

/// What the site's scheduled job receives ([`crate::App::cron`]).
///
/// It writes the shared data (`shared_d1`, `shared_kv`), and it does not purge by itself: [`Cron::purge_later`] records
/// what to purge, and the same scheduled run purges it after the job.
///
/// Trust in the data a job writes is a separate matter from being able to write it: Hermet always checks trusted HTML
/// when it is read.
pub struct Cron {
    bindings: Bindings,
    /// The purge queue D1 (`App::purge_queue`)
    queue: Option<&'static str>,
}

impl Cron {
    pub(crate) fn new(bindings: Bindings, queue: Option<&'static str>) -> Self {
        Cron { bindings, queue }
    }

    /// A D1 the Shared Renderer reads (declared with `App::shared_d1`), writable. The same database `bindings().d1(name)`
    /// gives; this one also checks the declaration.
    pub fn shared_d1(
        &self,
        name: impl crate::BindingName<crate::D1>,
    ) -> crate::Result<worker::D1Database> {
        let name = name.binding_name();
        if !crate::is_shared(name, &self.bindings.shared.d1) {
            return Err(worker::Error::RustError(format!(
                "{name} is not a shared-data D1 declared with App::shared_d1"
            )));
        }
        self.bindings.env.d1(name)
    }

    /// A KV the Shared Renderer reads (declared with `App::shared_kv`), readable and writable. The same store
    /// `bindings().kv(name)` gives. In production a value written here may take a while to be read everywhere (KV is
    /// eventually consistent): see `Shared::kv_text`.
    pub fn shared_kv(
        &self,
        name: impl crate::BindingName<crate::Kv>,
    ) -> crate::Result<worker::kv::KvStore> {
        let name = name.binding_name();
        if !crate::is_shared(name, &self.bindings.shared.kv) {
            return Err(worker::Error::RustError(format!(
                "{name} is not a shared-data KV declared with App::shared_kv"
            )));
        }
        self.bindings.env.kv(name)
    }

    /// The site's D1, KV, R2, secrets and variables.
    pub fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    /// Records what to purge in the purge queue (`App::purge_queue`). After the job, the same scheduled run processes the
    /// queue.
    pub async fn purge_later(&self, items: &[crate::Purge]) -> crate::Result<()> {
        let db = self
            .queue
            .ok_or_else(|| worker::Error::RustError("App::purge_queue is not declared".into()))?;
        crate::runtime::enqueue(&self.bindings.env, db, items)
            .await
            .map_err(|e| worker::Error::RustError(format!("{e:?}")))
    }

    /// The binding that sends email (same as [`Deps::email`](crate::Deps::email)): a scheduled job sends a report or a
    /// reminder with it.
    pub fn email(
        &self,
        name: impl crate::BindingName<crate::Email>,
    ) -> crate::Result<worker::SendEmail> {
        self.bindings.email(name.binding_name())
    }

    /// The binding that sends to a queue (same as [`Deps::queue`](crate::Deps::queue)): a scheduled job hands each piece
    /// of its work to a consumer.
    pub fn queue<T>(&self, name: crate::Queue<T>) -> crate::Result<crate::QueueSender<T>> {
        self.bindings.queue(name)
    }

    /// The binding that calls a model of Workers AI (same as [`Deps::ai`](crate::Deps::ai)). A call is billed.
    pub fn ai(&self, name: impl crate::BindingName<crate::Ai>) -> crate::Result<worker::Ai> {
        self.bindings.ai(name.binding_name())
    }

    /// A room of a WebSocket route, to send to (same as [`Deps::room`](crate::Deps::room)).
    pub fn room<B: 'static, H: 'static, S: 'static>(
        &self,
        route: crate::WebSocketRoute<B, H, S>,
        room: &str,
    ) -> crate::RoomCall<H> {
        crate::websocket::room_call(&self.bindings.env, self.bindings.websockets, route, room)
    }
}

/// What a callback of a room receives (`.opened(…)`, `.message(…)`, `.closed(…)` and `.from_handler(…)` of a WebSocket
/// route): the room it runs in, the send to the whole room, and the room's storage. `ToBrowser` is the third type of the
/// route's constant ([`crate::WebSocketRoute`]), what the route sends to browsers.
///
/// It gives neither a socket nor the object's state: a message leaves a room only through Hermet's send. It has no
/// bindings either, and nothing of a request: a callback runs in the room's object, not in the Gate.
pub struct Room<ToBrowser> {
    inner: crate::websocket::RoomInner,
    types: std::marker::PhantomData<fn(ToBrowser)>,
}

impl<ToBrowser> Room<ToBrowser> {
    pub(crate) fn new(inner: crate::websocket::RoomInner) -> Self {
        Room {
            inner,
            types: std::marker::PhantomData,
        }
    }
}

impl<S: serde::Serialize> Room<S> {
    /// The ID of the route this room belongs to.
    pub fn route_id(&self) -> &'static str {
        self.inner.route_id
    }

    /// The room's name, as the route's function gave it.
    pub fn room_name(&self) -> &str {
        &self.inner.name
    }

    /// Sends a message to every connection of the room, the sender's included. A message over
    /// [`WEBSOCKET_MESSAGE_MAX`](crate::WEBSOCKET_MESSAGE_MAX) is sent to no one, and the connections stay open.
    ///
    /// A member's connection whose session has expired receives nothing, also before the room has closed it.
    ///
    /// **The send waits where the room first checks its members.** A member's connection whose session was last
    /// confirmed a minute ago or more is checked against the session store before the message goes out: a session
    /// that has ended is closed and receives nothing, and one that could not be checked (KV did not answer)
    /// receives nothing until a later check succeeds, while the other connections receive the message as usual.
    /// A message not sent for that reason is not sent later. No other event of the room is delivered during the
    /// check, so messages leave the room in the order of the sends. Most sends read nothing and do not wait.
    pub async fn send_to_room(&self, message: &S) -> Result<(), crate::RoomSendError> {
        self.inner.send(message).await
    }

    /// The room's storage: what this room keeps, apart from every other room.
    pub fn storage(&self) -> crate::RoomStorage {
        self.inner.storage()
    }
}

/// What the functions of an [`crate::EmailLogin`] declared `.with_locale::<Lang>()` receive first: the page shown again
/// for an address that is not one, the one for a code that is not accepted, and the email that carries the code.
///
/// The language is the one of the form the visitor sent, which `{hermet:lang-field}` writes in it: for the address and
/// the email, the form that sent the address; for a code, the form that sent the code. As with [`Form`], the Gate
/// refuses with 400 a form whose field is missing, empty, sent twice, or not one of the site's languages, before a code
/// is counted, sent or used. The language is for what the answer shows: it does not decide who logs in.
pub struct Login<L: SiteLocale = NoLocale> {
    #[cfg_attr(not(feature = "locales"), allow(dead_code))]
    pub(crate) locale: L::Current,
}

#[cfg(feature = "locales")]
impl<L: Locale> Login<L> {
    /// The language of the form the visitor sent.
    pub fn locale(&self) -> L {
        self.locale
    }

    /// The page to show again (422), written in the form's language: `{hermet:lang}`, `{hermet:dir}` and
    /// `{hermet:lang-field}` write it, and its Server Islands run in it. As [`Form::invalid_page`].
    pub fn invalid_page<U: crate::Template + crate::DocumentTemplate>(
        &self,
        document: &U,
    ) -> crate::InvalidPage {
        crate::InvalidPage::of_in(self.locale, document)
    }

    /// As [`Login::invalid_page`], for a view put in the site's layout, as [`Form::invalid_page_in_layout`].
    pub fn invalid_page_in_layout<V, U, M>(&self, view: V, layout: M) -> crate::InvalidPage
    where
        V: crate::Template,
        U: crate::Template + crate::DocumentTemplate,
        M: FnOnce(crate::PageMain<V>) -> U,
    {
        crate::InvalidPage::in_layout_in(self.locale, view, layout)
    }
}
