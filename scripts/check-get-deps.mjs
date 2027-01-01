// Checks, by compiling for wasm32, that the contexts of the GET entry points (hermet::context) cannot call session operations
// or purge. It compiles a site's crate for the target a site is built for; the compile_fail doctests of `context.rs` run natively.
//
//  - Compiles: what every GET context has (bindings(), shared(), cookie(), session()), and login_url() on a Server Island.
//    Deps's sessions() and purge(), and those of context::ApiPost and context::Form (controls: they do exist)
//  - Fails: sessions(), purge() and queue() on context::ServerIsland, context::ServerIslandWithQuery, context::ApiGet,
//    context::LoggedInApiGet and context::WebSocket (each separately), and passing one of them where `&Deps` is asked for
//  - The contexts of a page have no bindings(), session(), cookie(), purge() or queue(), and shared() is on the two that
//    read the shared data only
//  - The same for a page given as a closure, whose context comes from the kind of page on its path (shared("/x"), bundled(…),
//    per_member(…), per_member_bundled(…), and App::routes): what the context has compiles with no type written, and what it
//    has not fails for that method, not for a type the compiler could not infer
//  - The same for a GET API whose path says who gets the answer (shared(…), bundled(…), logged_in(…), only_for(…)): what is
//    cached for everyone reaches no session, cookie, query or bindings, and what is per user has no cache to choose
//  - At cloudflare_access(…) the handler reads identity() and has no session(), and a handler for the site's own users has no
//    identity(). An answer there has no cache to choose, and the member types of the site do not go on it. The same for a
//    form there. A Server Island has identity() as an Option, and the load of a page has none
//  - A POST API says who may call it in the same way. What 0.13.0 had (`.only_for(…)` after an API, `Download`) does not compile,
//    and the compiler says how it is written now
//  - What the GET contexts hold (GetDeps) is Hermet's own: a site cannot name it. No case below goes through it, so a case
//    fails for the method it is about, and not because the type is private
//  - What nobody is logged in for: context::Webhook, context::ProgramApi, context::Queue and context::IncomingEmail purge now (purge()), context::Cron records what to purge
//    (purge_later()), and none has the other's method or sessions(). context::Room has neither, and no bindings()
//  - Queues: queue() compiles on the contexts that may change something, and fails on those of a GET, on Shared and on Bindings
//    A consumer (App::consumer) is a function or a closure that captures nothing; one that captures does not compile
//  - Workers AI: ai() likewise. A call is billed, and a GET arrives when someone merely follows a link
//  - The type of a queue's messages, in a copy of examples/queue: hermet::bindings! says it once, and what is sent and what
//    the consumer reads are checked against it. A queue without its type does not compile either
//  - Durable Objects: Bindings::durable_object() compiles wherever Bindings is reached (a GET too: it may read),
//    and fails on Shared (what the load of a shared page receives) and with a constant of another kind
//
// Usage: node scripts/check-get-deps.mjs (needs the wasm32-unknown-unknown target)
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const repo = path.resolve(import.meta.dirname, "..");
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hermet-get-deps-"));
let failed = 0;
// Wrap from right after creation (so a failure during setup does not leave the temporary folder behind)
try {
fs.mkdirSync(path.join(dir, "src"));
fs.writeFileSync(path.join(dir, "Cargo.toml"), `[package]
name = "get-deps-check"
version = "0.0.0"
edition = "2021"
publish = false

[lib]
path = "src/lib.rs"

[dependencies]
hermet = { path = ${JSON.stringify(path.join(repo, "crates/hermet"))} }

[workspace]
`);
// Resolve with the same dependency versions
fs.copyFileSync(path.join(repo, "Cargo.lock"), path.join(dir, "Cargo.lock"));

// A site's crate with a view, for the cases of a page given as a closure. `body` makes the App
const closurePage = (body) => `
#![allow(unused_imports, dead_code)]
use hermet::{bundled, per_member, per_member_bundled, shared, Cache, Member, Page};
const EDITOR: Member = Member::new("editor");
pub struct View { text: String }
hermet::template!(View, "view.html");
fn view() -> View { View { text: String::new() } }
async fn other(_ctx: hermet::context::BundledPage) -> hermet::Result<View> { Ok(view()) }
pub fn app(generated: &'static hermet::Generated) -> hermet::App {${body}
}`;
// A site's crate for the cases of a GET API. `body` adds to the App
const getApi = (body) => `
#![allow(unused_imports)]
use hermet::{bundled, only_for, shared, logged_in, Api, App, Cache, File, FileKind, Json, Limit, Member, Text};
const EDITOR: Member = Member::new("editor");
pub fn add(app: App) -> App {${body}
}`;
// The same, with an application of Cloudflare Access
const accessApi = (body) => `
#![allow(unused_imports)]
use hermet::{bundled, cloudflare_access, context, logged_in, only_for, per_member, shared, AccessApp, Api, App, Cache, File, Form, Json, Limit, LocalUrl, Member, Page, Redirect, Reject, Text};
const EDITOR: Member = Member::new("editor");
const STAFF: AccessApp = AccessApp::new("bookstore", "4714c1358e65fe4b408ad6d432a5f878f08194bdb4752441fd56faefa9b2b6f2");
pub fn add(app: App) -> App {${body}
}`;
fs.writeFileSync(path.join(dir, "src/view.html"), `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>View</title>
</head>
<body>
<p>{text}</p>
</body>
</html>
`);

const cases = [
  ...["ServerIsland", "ServerIslandWithQuery", "ApiGet", "LoggedInApiGet", "WebSocket"].map((type) => ({ name: `control: what a GET reads can be called on context::${type}`, ok: true, code: `
pub fn f(ctx: hermet::context::${type}) {
    let _ = (ctx.bindings(), ctx.shared(), ctx.cookie("cart"), ctx.session());${type.startsWith("ServerIsland") ? "\n    let _ = ctx.login_url();" : ""}
}` })),
  { name: "control: sessions() and purge() can be called on Deps", ok: true, code: `
pub async fn f(d: hermet::Deps) {
    let _ = d.sessions().end().await;
    let _ = d.purge(&[]).await;
}` },
  ...["ApiPost", "Form"].map((type) => ({ name: `control: sessions(), purge(), queue() and ai() can be called on context::${type}`, ok: true, code: `
pub async fn f(ctx: hermet::context::${type}) {
    const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
    let _ = ctx.sessions().end().await;
    let _ = ctx.purge(&[]).await;
    let _ = ctx.queue(JOBS);
    const AI: hermet::Ai = hermet::Ai::binding("AI");
    let _ = ctx.ai(AI);
}` })),
  ...["ServerIsland", "ServerIslandWithQuery", "ApiGet", "LoggedInApiGet", "WebSocket"].flatMap((type) => ["sessions()", "purge(&[])", 'queue("JOBS")', 'ai("AI")'].map((call) => ({ name: `${call} cannot be called on context::${type}`, ok: false, want: `no method named \`${call.split("(")[0]}\``, code: `
pub fn f(ctx: hermet::context::${type}) {
    let _ = ctx.${call};
}` }))),
  ...["Webhook", "Queue", "IncomingEmail", "ProgramApi"].map((type) => ({ name: `control: purge(), queue(), email() and ai() can be called on context::${type}`, ok: true, code: `
pub async fn f(ctx: hermet::context::${type}) {
    const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
    const MAIL: hermet::Email = hermet::Email::binding("MAIL");
    let _ = ctx.purge(&[]).await;
    let _ = (ctx.queue(JOBS), ctx.email(MAIL), ctx.ai("AI"));
}` })),
  { name: "control: purge_later(), shared_d1(), queue(), email() and ai() can be called on context::Cron", ok: true, code: `
pub async fn f(ctx: hermet::context::Cron) {
    const JOBS: hermet::Queue<u32> = hermet::Queue::binding("JOBS");
    const MAIL: hermet::Email = hermet::Email::binding("MAIL");
    let _ = ctx.purge_later(&[]).await;
    let _ = (ctx.shared_d1("DB"), ctx.queue(JOBS), ctx.email(MAIL), ctx.ai("AI"));
}` },
  ...[["Webhook", "sessions()"], ["Webhook", "purge_later(&[])"], ["ProgramApi", "sessions()"], ["ProgramApi", "purge_later(&[])"], ["CallerCheck", "purge(&[])"], ["CallerCheck", 'queue("JOBS")'], ["CallerCheck", 'ai("AI")'], ["Room<String>", 'ai("AI")'], ["Queue", "sessions()"], ["Queue", "purge_later(&[])"], ["IncomingEmail", "session()"], ["IncomingEmail", "sessions()"], ["IncomingEmail", "purge_later(&[])"], ["Cron", "sessions()"], ["Cron", "purge(&[])"], ["Room<String>", "bindings()"], ["Room<String>", "purge(&[])"]].map(([type, call]) => ({ name: `${call} cannot be called on context::${type}`, ok: false, want: `no method named \`${call.split("(")[0]}\``, code: `
pub fn f(ctx: hermet::context::${type}) {
    let _ = ctx.${call};
}` })),
  // In one crate for each context: rustc reports every one of these calls
  ...[["Page", []], ["BundledPage", ["shared()"]], ["MemberPage", []], ["BundledMemberPage", ["shared()"]]].map(([type, more]) => {
    const calls = ["bindings()", "session()", 'cookie("cart")', "sessions()", "purge(&[])", 'queue("JOBS")', 'ai("AI")', ...more];
    return { name: `${calls.join(", ")} cannot be called on context::${type}`, ok: false, want: calls.map((call) => `no method named \`${call.split("(")[0]}\` found for struct`), code: `
pub fn f(ctx: hermet::context::${type}) {
${calls.map((call) => `    let _ = ctx.${call};`).join("\n")}
}` };
  }),
  // The kind of page on the path (Page::at(shared("/x"), |ctx| …)) gives a closure its context: ctx has no type written in
  // these cases. In one crate for each kind, through the free function and through App::routes
  { name: "control: closures of the four kinds call what their context has, with no type written", ok: true, code: closurePage(`
    let site = hermet::App::new(generated);
    let routes = site.routes();
    site.page(Page::at(shared("/a/{id}"), |ctx| async move { let _ = ctx.shared(); Ok(View { text: ctx.params().require("id")?.to_string() }) }).cache(Cache::None))
        .page(Page::at(routes.shared("/b"), |ctx| async move { let _ = ctx.shared(); Ok(Some(view())) }).cache(Cache::Ttl(60)))
        .page(Page::at(bundled("/c"), |ctx| async move { let _ = ctx.params(); Ok(view()) }).until_deploy())
        .page(Page::at(routes.bundled("/d"), |ctx| async move { let _ = ctx.params(); Ok(view()) }).prerender())
        .page(Page::at(per_member("/e"), |ctx| async move { let _ = ctx.shared(); Ok(View { text: ctx.member().name().to_string() }) }).only_for([EDITOR]).cache(Cache::None))
        .page(Page::at(routes.per_member("/f"), |ctx| async move { let _ = ctx.shared(); Ok(View { text: ctx.member().name().to_string() }) }).only_for([EDITOR]).cache(Cache::None))
        .page(Page::at(per_member_bundled("/g"), |ctx| async move { Ok(View { text: ctx.member().name().to_string() }) }).only_for([EDITOR]).until_deploy())
        .page(Page::at(routes.per_member_bundled("/h"), |ctx| async move { Ok(View { text: ctx.member().name().to_string() }) }).only_for([EDITOR]).until_deploy())`) },
  ...[["shared", "hermet::context::Page", ["member()"]], ["bundled", "BundledPage", ["shared()", "member()"]], ["per_member", "MemberPage", []], ["per_member_bundled", "BundledMemberPage", ["shared()"]]].flatMap(([kind, type, more]) => [kind, `routes.${kind}`].map((route) => {
    const calls = ["bindings()", "session()", 'cookie("cart")', "sessions()", "purge(&[])", 'queue("JOBS")', 'ai("AI")', ...more];
    return { name: `${calls.join(", ")} cannot be called in a closure at ${route}(…)`, ok: false, want: calls.map((call) => `no method named \`${call.split("(")[0]}\` found for struct \`${type}<L>\``), code: closurePage(`
    let site = hermet::App::new(generated);
    let routes = site.routes();
    let _ = &routes;
    let _ = Page::at(${route}("/x"), |ctx| async move {
${calls.map((call) => `        let _ = ctx.${call};`).join("\n")}
        Ok(view())
    });
    site`) };
  })),
  { name: "a closure page that reads the shared data cannot be until_deploy() or prerender(), and one per member type has no cache before only_for(…)", ok: false, want: [
    ...["until_deploy", "prerender"].map((method) => `no method named \`${method}\` found for struct \`PageAt<Live, View,`),
    ...["cache", "until_deploy"].map((method) => `no method named \`${method}\` found for struct \`MemberPageAt<`),
  ], code: closurePage(`
    let _ = Page::at(shared("/x"), |ctx| async move { let _ = ctx.shared(); Ok(view()) }).until_deploy();
    let _ = Page::at(shared("/x"), |ctx| async move { let _ = ctx.shared(); Ok(view()) }).prerender();
    let _ = Page::at(per_member("/x"), |ctx| async move { let _ = ctx.member(); Ok(view()) }).cache(Cache::None);
    let _ = Page::at(per_member_bundled("/x"), |ctx| async move { let _ = ctx.member(); Ok(view()) }).until_deploy();
    hermet::App::new(generated)`) },
  // The same for a GET API: who gets the answer is on the path
  { name: "control: closures of the GET APIs call what their context has, with no type written", ok: true, code: getApi(`
    app.api(Api::get("/a", |ctx| async move { let _ = (ctx.bindings(), ctx.shared(), ctx.cookie("c")); Ok((ctx.session().is_some(), ctx.query().get("q").map(str::to_string))) }))
        .api(Api::get(shared("/b/{id}"), |ctx| async move { let _ = ctx.shared(); Ok(Text::plain(ctx.params().require("id")?)) }).cache(Cache::Ttl(60)))
        .api(Api::get(shared("/c"), |ctx| async move { let _ = ctx.shared(); Ok(Some(File::r2(FileKind::Mpeg, "AUDIO", "c.mp3"))) }).cache(Cache::None))
        .api(Api::get(bundled("/d"), |ctx| async move { let _ = ctx.params(); Ok(Text::plain("d")) }).until_deploy())
        .api(Api::get(logged_in("/e"), |ctx| async move { let _ = (ctx.bindings(), ctx.shared(), ctx.cookie("c"), ctx.params()); Ok(Text::json(&(&ctx.session().user.id, ctx.query().get("q")))?) }))
        .api(Api::get(only_for([EDITOR], "/f"), |ctx| async move { let _ = ctx.session().member; Ok(None::<File>) }).limit(Limit::brake("BRAKE").per_client()))`) },
  ...[["shared", "SharedApiGet", ["bindings()", "session()", 'cookie("cart")', "query()"]], ["bundled", "BundledApiGet", ["shared()", "bindings()", "session()", 'cookie("cart")', "query()"]], ["logged_in", "LoggedInApiGet", []]].map(([kind, type, more]) => {
    const calls = ["sessions()", "purge(&[])", 'queue("JOBS")', 'ai("AI")', ...more];
    return { name: `${calls.join(", ")} cannot be called in a closure at Api::get(${kind}(…), …)`, ok: false, want: calls.map((call) => `no method named \`${call.split("(")[0]}\` found for struct \`${type}\``), code: getApi(`
    let _ = Api::get(${kind}("/x"), |ctx| async move {
${calls.map((call) => `        let _ = ctx.${call};`).join("\n")}
        Ok(Text::plain(""))
    });
    app`) };
  }),
  { name: "a GET API per user has no cache, one for everyone no member types, and a file is not until_deploy()", ok: false, want: [
    ...["cache", "until_deploy"].map((method) => `no method named \`${method}\` found for struct \`LoggedInApi\``),
    "`Api::only_for` has moved to the route", "no method named `only_for` found for struct `CachedApiAt", "no method named `until_deploy` found for struct `CachedApiAt",
  ], code: getApi(`
    let _ = Api::get(logged_in("/x"), |_ctx| async { Ok(Text::plain("")) }).cache(Cache::None);
    let _ = Api::get(logged_in("/x"), |_ctx| async { Ok(Text::plain("")) }).until_deploy();
    let _ = Api::get(only_for([EDITOR], "/x"), |_ctx| async { Ok(Text::plain("")) }).only_for([EDITOR]);
    let _ = Api::get(shared("/x"), |_ctx| async { Ok(Text::plain("")) }).only_for([EDITOR]);
    let _ = Api::get(shared("/x"), |_ctx| async { Ok(File::r2(FileKind::Mpeg, "AUDIO", "x")) }).until_deploy();
    app`) },
  // Who Cloudflare Access let in: neither the session nor the identity stands in for the other
  { name: "control: closures at cloudflare_access(…) call what their context has, with no type written", ok: true, code: accessApi(`
    app.api(Api::get(cloudflare_access(STAFF, "/a"), |ctx| async move { let _ = (ctx.bindings(), ctx.shared(), ctx.cookie("c"), ctx.params(), ctx.query()); Ok(Text::json(&(ctx.identity().subject(), ctx.identity().email()))?) }).limit(Limit::brake("BRAKE").per_client()))
        .api(Api::get(cloudflare_access(STAFF, &String::from("/b/{id}")), |ctx| async move { let _ = ctx.identity(); Ok(None::<File>) }))
        .api(Api::post(cloudflare_access(STAFF, "/c"), |ctx, body| async move { let _ = (ctx.bindings(), ctx.sessions(), ctx.shared()); ctx.purge(&[]).await?; Ok(Json::new((ctx.identity().email().to_string(), body.json::<u32>()?))) }))`) },
  { name: "session(), sessions(), purge() and queue() cannot be called in a closure at Api::get(cloudflare_access(…), …)", ok: false, want: ["session", "sessions", "purge", "queue"].map((call) => `no method named \`${call}\` found for struct \`AccessApiGet\``), code: accessApi(`
    let _ = Api::get(cloudflare_access(STAFF, "/x"), |ctx| async move {
        let _ = ctx.session();
        let _ = ctx.sessions();
        let _ = ctx.purge(&[]);
        let _ = ctx.queue("JOBS");
        Ok(Text::plain(""))
    });
    app`) },
  { name: "session() cannot be called in a closure at Api::post(cloudflare_access(…), …)", ok: false, want: "no method named `session` found for struct `AccessApiPost`", code: accessApi(`
    app.api(Api::post(cloudflare_access(STAFF, "/x"), |ctx, _body| async move { let _ = ctx.session(); Ok(Json::new(1)) }))`) },
  { name: "identity() cannot be called where the site's own session decides, or where nothing does", ok: false, want: ["ApiGet", "LoggedInApiGet", "ApiPost", "LoggedInApiPost"].map((type) => `no method named \`identity\` found for struct \`${type}\``), code: accessApi(`
    let _ = Api::get("/a", |ctx| async move { let _ = ctx.identity(); Ok(1) });
    let _ = Api::get(logged_in("/b"), |ctx| async move { let _ = ctx.identity(); Ok(Text::plain("")) });
    let _ = Api::post("/c", |ctx, _body| async move { let _ = ctx.identity(); Ok(Json::new(1)) });
    let _ = Api::post(only_for([EDITOR], "/d"), |ctx, _body| async move { let _ = ctx.identity(); Ok(Json::new(1)) });
    app`) },
  { name: "an answer at cloudflare_access(…) has no cache, and no member types", ok: false, want: ["cache", "until_deploy", "only_for"].map((method) => `no method named \`${method}\` found for struct \`AccessApi\``), code: accessApi(`
    let _ = Api::get(cloudflare_access(STAFF, "/x"), |_ctx| async { Ok(Text::plain("")) }).cache(Cache::None);
    let _ = Api::get(cloudflare_access(STAFF, "/x"), |_ctx| async { Ok(Text::plain("")) }).until_deploy();
    let _ = Api::get(cloudflare_access(STAFF, "/x"), |_ctx| async { Ok(Text::plain("")) }).only_for([EDITOR]);
    app`) },
  { name: "control: a closure of a form at cloudflare_access(…) calls what its context has, with no type written", ok: true, code: accessApi(`
    app.form(Form::at(cloudflare_access(STAFF, "/a"), |ctx, form| async move {
        let _ = (ctx.bindings(), ctx.sessions(), ctx.shared(), ctx.identity().subject(), form.get("x"));
        ctx.purge(&[]).await?;
        Ok(Redirect::to(LocalUrl::new("/").ok_or(Reject::BadRequest)?))
    }).limit(Limit::brake("BRAKE").per_client()).only_for([EDITOR]))
    .form(Form::at(cloudflare_access(STAFF, &String::from("/b")), named))`) + `
async fn named(ctx: context::AccessForm, _form: hermet::FormData) -> Result<Redirect, Reject> { let _ = ctx.identity(); Err(Reject::BadRequest) }` },
  { name: "session() cannot be called in a closure of a form at cloudflare_access(…), and identity() in one of another form", ok: false, want: ["no method named `session` found for struct `AccessForm<_>`", "no method named `identity` found for struct `hermet::context::Form<_>`"], code: accessApi(`
    app.form(Form::at(cloudflare_access(STAFF, "/a"), |ctx, _form| async move { let _ = ctx.session(); Err(Reject::BadRequest) }))
        .form(Form::at("/b", |ctx, _form| async move { let _ = ctx.identity(); Err(Reject::BadRequest) }))`) },
  { name: "a form has one application", ok: false, want: "AccessRoute", code: accessApi(`
    app.form(Form::at(cloudflare_access(STAFF, cloudflare_access(STAFF, "/a")), |_ctx, _form| async move { Err(Reject::BadRequest) }))`) },
  { name: "control: a Server Island asks whether there is a person", ok: true, code: `
pub fn island(ctx: hermet::context::ServerIsland) -> Option<String> { ctx.identity().map(|who| who.email().to_string()) }
pub fn with_query(ctx: hermet::context::ServerIslandWithQuery) -> Option<String> { ctx.identity().map(|who| who.subject().to_string()) }` },
  { name: "what makes the HTML of a page has no identity()", ok: false, want: ["hermet::context::Page", "BundledPage", "MemberPage", "BundledMemberPage"].map((type) => `no method named \`identity\` found for reference \`&${type}\``), code: `
use hermet::context::{BundledMemberPage, BundledPage, MemberPage, Page};
pub fn a(ctx: &Page) { let _ = ctx.identity(); }
pub fn b(ctx: &BundledPage) { let _ = ctx.identity(); }
pub fn c(ctx: &MemberPage) { let _ = ctx.identity(); }
pub fn d(ctx: &BundledMemberPage) { let _ = ctx.identity(); }` },
  // A POST API says who may call it on its path too
  { name: "control: closures of the POST APIs call what their context has, with no type written", ok: true, code: getApi(`
    app.api(Api::post("/a", |ctx, body| async move { let _ = (ctx.bindings(), ctx.sessions()); Ok(Json::new((ctx.session().is_some(), body.json::<u32>()?))) }))
        .api(Api::post(logged_in("/b"), |ctx, body| async move { let _ = (ctx.bindings(), ctx.sessions()); Ok(Json::new((ctx.session().user.id.clone(), body.json::<u32>()?))) }))
        .api(Api::post(only_for([EDITOR], "/c"), |ctx, _body| async move { ctx.purge(&[]).await?; Ok(Json::new(ctx.session().member.name())) }).limit(Limit::brake("BRAKE").per_client()))`) },
  { name: "a POST API is not cached, so it does not go at shared(…)", ok: false, want: ["`Api::post` cannot take this route with this handler", "`shared(…)` and `bundled(…)` are for an answer that is cached, and a POST is never cached"], code: getApi(`
    app.api(Api::post(shared("/x"), |_ctx, _body| async { Ok(Json::new(1)) }))`) },
  // What 0.13.0 had is told what it is now
  { name: "the member types written after an API are told to go on its route", ok: false, want: ["`Api::only_for` has moved to the route", "before: `Api::get(\"/x\", handler).only_for([EDITOR])`", "after:  `Api::get(only_for([EDITOR], \"/x\"), handler)`"], code: getApi(`
    app.api(Api::get("/x", |_ctx| async { Ok(1) }).only_for([EDITOR])).api(Api::post("/x", |_ctx, _body| async { Ok(Json::new(1)) }).only_for([EDITOR]))`) },
  { name: "Download is told that it is part of Api::get", ok: false, want: ["`Download` is now part of `Api::get`, with who gets the answer on the path", "is `.api(Api::get(logged_in(\"/x\"), handler))`, and with `.only_for([EDITOR])` it is `.api(Api::get(only_for([EDITOR], \"/x\"), handler))`", "`Api::only_for` has moved to the route"], code: getApi(`
    async fn report() {}
    app.download(hermet::Download::private("/x", report).only_for([EDITOR])).download(hermet::Download::public("/y", report).cache(Cache::Ttl(60)))`) },
  { name: "a GET API for everyone does not go in the App before its cache is chosen", ok: false, want: "`App::api` cannot take `CachedApiAt`", code: getApi(`
    app.api(Api::get(shared("/x"), |_ctx| async { Ok(Text::plain("")) }))`) },
  { name: "a named load of another kind does not go at shared(…)", ok: false, want: ["expected function signature `fn(hermet::context::Page) -> _`", "found function signature `fn(BundledPage) -> _`"], code: closurePage(`
    let _ = Page::at(shared("/x"), other);
    hermet::App::new(generated)`) },
  { name: "a closure that takes Shared is told to put the kind of page on the path", ok: false, want: ["cannot be registered as a page with `Page::at`", "a closure goes with the kind of page on the path, and its argument needs no type: `Page::at(shared(\"/x\"), |ctx| async move { … })`"], code: closurePage(`
    let _ = Page::at("/x", |shared: hermet::Shared| async move { let _ = shared; Ok(view()) });
    hermet::App::new(generated)`) },
  { name: "queue() cannot be called on Shared (what a page's load receives)", ok: false, want: "no method named `queue`", code: `
pub fn f(s: hermet::Shared) {
    let _ = s.queue("JOBS");
}` },
  { name: "queue() cannot be called on Bindings (every GET context gives one)", ok: false, want: "method `queue` is private", code: `
pub fn f(ctx: hermet::context::ServerIsland) {
    let _ = ctx.bindings().queue("JOBS");
}` },
  { name: "ai() cannot be called on Shared (what a page's load receives)", ok: false, want: "no method named `ai`", code: `
pub fn f(s: hermet::Shared) {
    let _ = s.ai("AI");
}` },
  { name: "ai() cannot be called on Bindings (every GET context gives one)", ok: false, want: "method `ai` is private", code: `
pub fn f(ctx: hermet::context::ServerIsland) {
    let _ = ctx.bindings().ai("AI");
}` },
  { name: "a binding of another kind is not Workers AI", ok: false, want: "`Email: BindingName<Ai>` is not satisfied", code: `
pub fn f(d: hermet::Deps) {
    const MAIL: hermet::Email = hermet::Email::binding("MAIL");
    let _ = d.ai(MAIL);
}` },
  { name: "control: a consumer is a function, or a closure that captures nothing", ok: true, code: `
pub async fn run(_ctx: hermet::context::Queue, _job: u32) -> Result<(), hermet::Retry> {
    Ok(())
}
pub fn f(app: hermet::App) -> hermet::App {
    const RUN: hermet::Consumer<u32> = hermet::Consumer::of("RUN", "jobs");
    const OTHER: hermet::Consumer<u32> = hermet::Consumer::of("OTHER", "other");
    app.consumer(RUN, run).consumer(OTHER, |_ctx, _job| async { Ok(()) })
}` },
  { name: "a consumer cannot be a closure that captures (it would hold state of one App)", ok: false, want: "closures can only be coerced to `fn` types if they do not capture any variables", code: `
pub fn f(app: hermet::App, prefix: String) -> hermet::App {
    const RUN: hermet::Consumer<u32> = hermet::Consumer::of("RUN", "jobs");
    app.consumer(RUN, move |_ctx, _job: u32| { let prefix = prefix.clone(); async move { let _ = prefix; Ok(()) } })
}` },
  { name: "a binding of another kind is not a queue", ok: false, want: "expected `Queue<_>`, found `Email`", code: `
pub fn f(d: hermet::Deps) {
    const MAIL: hermet::Email = hermet::Email::binding("MAIL");
    let _ = d.queue(MAIL);
}` },
  { name: "control: durable_object() can be called wherever Bindings is reached, a GET's context included", ok: true, code: `
pub fn f(d: hermet::Deps, g: hermet::context::ServerIsland, w: hermet::context::Webhook, c: hermet::context::Cron, q: hermet::context::Queue) {
    const COUNTER: hermet::DurableObject = hermet::DurableObject::binding("COUNTER");
    let _ = (d.bindings().durable_object(COUNTER), g.bindings().durable_object(COUNTER), w.bindings().durable_object(COUNTER), c.bindings().durable_object(COUNTER), q.bindings().durable_object("COUNTER"));
}` },
  { name: "durable_object() cannot be called on Shared (what a shared page's load receives)", ok: false, want: "no method named `durable_object`", code: `
pub fn f(s: hermet::Shared) {
    let _ = s.durable_object("COUNTER");
}` },
  { name: "a binding of another kind is not a Durable Object", ok: false, want: "`D1: BindingName<DurableObject>` is not satisfied", code: `
pub fn f(d: hermet::Deps) {
    const DB: hermet::D1 = hermet::D1::binding("DB");
    let _ = d.bindings().durable_object(DB);
}` },
  { name: "control: context::ApiPost and context::Form go where `&Deps` is asked for", ok: true, code: `
pub fn f<'a>(post: &'a hermet::context::ApiPost, form: &'a hermet::context::Form) -> [&'a hermet::Deps; 2] {
    [post, form]
}` },
  ...["ServerIsland", "ServerIslandWithQuery", "ApiGet", "LoggedInApiGet", "WebSocket"].map((type) => ({ name: `context::${type} does not go where \`&Deps\` is asked for`, ok: false, want: "expected `&Deps`, found `&", code: `
pub fn f(ctx: &hermet::context::${type}) -> &hermet::Deps {
    ctx
}` })),
  { name: "context::AccessApiGet does not go where `&Deps` is asked for", ok: false, want: "expected `&Deps`, found `&", code: `
pub fn f(ctx: &hermet::context::AccessApiGet) -> &hermet::Deps {
    ctx
}` },
  { name: "a site cannot name what the GET contexts hold", ok: false, want: "struct `GetDeps` is private", code: `
pub fn f(_: hermet::GetDeps) {}` },
  // The type of a queue's messages (Issue #505), in a copy of examples/queue: its build writes the constants from
  // cloudflare.rs. `edit` is [file, what is there, what is put in its place]
  { name: "control: a form sends a queue's type, and its consumers read it (examples/queue)", ok: true, edit: [] },
  { name: "a value of another type cannot be sent to a queue", ok: false, want: "this queue carries `Job`, and what is sent is `&u32`", edit: ["src/jobs.rs", "send_batch(jobs)", "send(&7u32)"] },
  { name: "a batch of another type cannot be sent to a queue", ok: false, want: "this queue carries `Job`, and what is sent is `u32`", edit: ["src/jobs.rs", "send_batch(jobs)", "send_batch([7u32])"] },
  { name: "a consumer cannot take another type than its queue is sent", ok: false, want: ["expected fn pointer `fn(hermet::context::Queue, Job) -> _`", "closure has signature: `fn(_, u32)"], edit: ["src/manifest.rs", ".consumer(RUN, jobs::run)", ".consumer(RUN, |_ctx, _job: u32| async { Ok(()) })"] },
  { name: "a consumer cannot be given another type than the queue it shares with a binding", ok: false, want: "expected `Consumer<u32>`, found `Consumer<Job>`", edit: ["src/lib.rs", "JOBS: Queue<crate::jobs::Job>,", "JOBS: Queue<crate::jobs::Job>, RUN: Consumer<u32>,"] },
  { name: "a constant brings no type of its name out of the bindings module", ok: false, want: "type alias `JOBS` is private", edit: ["src/manifest.rs", "pub fn app()", "pub fn message(_: crate::bindings::JOBS) {}\npub fn app()"] },
  { name: "a queue the site sends to needs its type", ok: false, want: "r#JOBS // from hermet::bindings! { JOBS: Queue<crate::YourMessage> }", edit: ["src/lib.rs", "JOBS: Queue<crate::jobs::Job>,", ""] },
  { name: "a queue the site only receives from needs its type", ok: false, want: "r#GIVEN_UP // from hermet::bindings! { GIVEN_UP: Consumer<crate::YourMessage> }", edit: ["src/lib.rs", "GIVEN_UP: Consumer<crate::jobs::Job>,", ""] },
];

// A copy of examples/queue, a package of its own: the paths to the crates are absolute, and `worker` is what hermet uses
const sample = path.join(repo, "examples/queue"), copy = path.join(dir, "queue");
fs.cpSync(sample, copy, { recursive: true, filter: (from) => ![".hermet", "build", "target", "tests"].includes(path.relative(sample, from)) });
const workerDependency = fs.readFileSync(path.join(repo, "Cargo.toml"), "utf8").match(/^worker = (.+)$/m)[1];
fs.writeFileSync(path.join(copy, "Cargo.toml"), fs.readFileSync(path.join(sample, "Cargo.toml"), "utf8")
  .replaceAll('"../../crates/', `"${repo.replaceAll("\\", "/")}/crates/`)
  .replace("worker = { workspace = true }", `worker = ${workerDependency}`) + "\n[workspace]\n");
fs.copyFileSync(path.join(repo, "Cargo.lock"), path.join(copy, "Cargo.lock"));

const target = path.join(repo, "target");
for (const c of cases) {
  const site = c.edit ? copy : dir;
  let restore = () => {};
  if (c.edit?.length) {
    const [file, from, to] = c.edit;
    const at = path.join(copy, file), before = fs.readFileSync(at, "utf8");
    if (before.split(from).length !== 2) throw new Error(`${file} of examples/queue no longer has ${from} once`);
    fs.writeFileSync(at, before.replace(from, () => to));
    restore = () => fs.writeFileSync(at, before);
  } else if (!c.edit) {
    fs.writeFileSync(path.join(dir, "src/lib.rs"), c.code.trim() + "\n");
  }
  const r = spawnSync("cargo", ["check", "--quiet", "--target", "wasm32-unknown-unknown", "--manifest-path", path.join(site, "Cargo.toml")], {
    encoding: "utf8",
    // Without colours: the compiler's lines are compared as text (CI sets CARGO_TERM_COLOR=always)
    env: { ...process.env, CARGO_TARGET_DIR: target, CARGO_TERM_COLOR: "never", ...(c.edit && { HERMET_MODE: "local" }) },
  });
  restore();
  const out = (r.stdout || "") + (r.stderr || "");
  // A failing case passes only when it fails for the expected reason (failing for another reason proves nothing about the type guard)
  const pass = c.ok ? r.status === 0 : r.status !== 0 && [c.want].flat().every((want) => out.includes(want));
  if (!pass) failed++;
  console.log(`${pass ? "OK  " : "NG  "} ${c.name}${pass ? "" : "\n" + out.split("\n").filter((l) => /error/.test(l)).slice(0, 5).join("\n")}`);
}
} finally {
  // Do not leave the temporary folder behind, even if an exception is thrown midway
  fs.rmSync(dir, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
