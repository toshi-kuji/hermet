// Checks, by compiling for wasm32, that the contexts of the GET entry points (hermet::context) cannot call session operations
// or purge. It compiles a site's crate for the target a site is built for; the compile_fail doctests of `context.rs` run natively.
//
//  - Compiles: what every GET context has (bindings(), shared(), cookie(), session()), and login_url() on a Server Island.
//    Deps's sessions() and purge(), and those of context::ApiPost and context::Form (controls: they do exist)
//  - Fails: sessions(), purge() and queue() on context::ServerIsland, context::ServerIslandWithQuery, context::ApiGet,
//    context::Download and context::WebSocket (each separately), and passing one of them where `&Deps` is asked for
//  - The contexts of a page have no bindings(), session(), cookie(), purge() or queue(), and shared() is on the two that
//    read the shared data only
//  - The same for a page given as a closure, whose context comes from the kind of page on its path (shared("/x"), bundled(…),
//    per_member(…), per_member_bundled(…), and App::routes): what the context has compiles with no type written, and what it
//    has not fails for that method, not for a type the compiler could not infer
//  - What the GET contexts hold (GetDeps) is Hermet's own: a site cannot name it. No case below goes through it, so a case
//    fails for the method it is about, and not because the type is private
//  - What nobody is signed in for: context::Webhook and context::Queue purge now (purge()), context::Cron records what to purge
//    (purge_later()), and none has the other's method or sessions(). context::Room has neither, and no bindings()
//  - Queues: queue() compiles on the contexts that may change something, and fails on those of a GET, on Shared and on Bindings
//    A consumer (App::consumer) is a function or a closure that captures nothing; one that captures does not compile
//  - Durable Objects: Bindings::durable_object() compiles wherever Bindings is reached (a GET too: it may read),
//    and fails on Shared (what the load of a shared page receives) and with a constant of another kind
//
// Usage: node scripts/check-get-deps.cjs (needs the wasm32-unknown-unknown target)
const { spawnSync } = require("child_process");
const fs = require("fs"), os = require("os"), path = require("path");

const repo = path.resolve(__dirname, "..");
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
  ...["ServerIsland", "ServerIslandWithQuery", "ApiGet", "Download", "WebSocket"].map((type) => ({ name: `control: what a GET reads can be called on context::${type}`, ok: true, code: `
pub fn f(ctx: hermet::context::${type}) {
    let _ = (ctx.bindings(), ctx.shared(), ctx.cookie("cart"), ctx.session());${type.startsWith("ServerIsland") ? "\n    let _ = ctx.login_url();" : ""}
}` })),
  { name: "control: sessions() and purge() can be called on Deps", ok: true, code: `
pub async fn f(d: hermet::Deps) {
    let _ = d.sessions().end().await;
    let _ = d.purge(&[]).await;
}` },
  ...["ApiPost", "Form"].map((type) => ({ name: `control: sessions(), purge() and queue() can be called on context::${type}`, ok: true, code: `
pub async fn f(ctx: hermet::context::${type}) {
    const JOBS: hermet::Queue = hermet::Queue::binding("JOBS");
    let _ = ctx.sessions().end().await;
    let _ = ctx.purge(&[]).await;
    let _ = ctx.queue(JOBS);
}` })),
  ...["ServerIsland", "ServerIslandWithQuery", "ApiGet", "Download", "WebSocket"].flatMap((type) => ["sessions()", "purge(&[])", 'queue("JOBS")'].map((call) => ({ name: `${call} cannot be called on context::${type}`, ok: false, want: `no method named \`${call.split("(")[0]}\``, code: `
pub fn f(ctx: hermet::context::${type}) {
    let _ = ctx.${call};
}` }))),
  ...["Webhook", "Queue"].map((type) => ({ name: `control: purge(), queue() and email() can be called on context::${type}`, ok: true, code: `
pub async fn f(ctx: hermet::context::${type}) {
    const JOBS: hermet::Queue = hermet::Queue::binding("JOBS");
    const MAIL: hermet::Email = hermet::Email::binding("MAIL");
    let _ = ctx.purge(&[]).await;
    let _ = (ctx.queue(JOBS), ctx.email(MAIL));
}` })),
  { name: "control: purge_later(), shared_d1(), queue() and email() can be called on context::Cron", ok: true, code: `
pub async fn f(ctx: hermet::context::Cron) {
    const JOBS: hermet::Queue = hermet::Queue::binding("JOBS");
    const MAIL: hermet::Email = hermet::Email::binding("MAIL");
    let _ = ctx.purge_later(&[]).await;
    let _ = (ctx.shared_d1("DB"), ctx.queue(JOBS), ctx.email(MAIL));
}` },
  ...[["Webhook", "sessions()"], ["Webhook", "purge_later(&[])"], ["Queue", "sessions()"], ["Queue", "purge_later(&[])"], ["Cron", "sessions()"], ["Cron", "purge(&[])"], ["Room<String>", "bindings()"], ["Room<String>", "purge(&[])"]].map(([type, call]) => ({ name: `${call} cannot be called on context::${type}`, ok: false, want: `no method named \`${call.split("(")[0]}\``, code: `
pub fn f(ctx: hermet::context::${type}) {
    let _ = ctx.${call};
}` })),
  // In one crate for each context: rustc reports every one of these calls
  ...[["Page", []], ["BundledPage", ["shared()"]], ["MemberPage", []], ["BundledMemberPage", ["shared()"]]].map(([type, more]) => {
    const calls = ["bindings()", "session()", 'cookie("cart")', "sessions()", "purge(&[])", 'queue("JOBS")', ...more];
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
    const calls = ["bindings()", "session()", 'cookie("cart")', "sessions()", "purge(&[])", 'queue("JOBS")', ...more];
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
  { name: "control: a consumer is a function, or a closure that captures nothing", ok: true, code: `
pub async fn run(_ctx: hermet::context::Queue, _job: u32) -> Result<(), hermet::Retry> {
    Ok(())
}
pub fn f(app: hermet::App) -> hermet::App {
    const RUN: hermet::Consumer = hermet::Consumer::of("RUN", "jobs");
    const OTHER: hermet::Consumer = hermet::Consumer::of("OTHER", "other");
    app.consumer(RUN, run).consumer(OTHER, |_ctx, _job: u32| async { Ok(()) })
}` },
  { name: "a consumer cannot be a closure that captures (it would hold state of one App)", ok: false, want: "closures can only be coerced to `fn` types if they do not capture any variables", code: `
pub fn f(app: hermet::App, prefix: String) -> hermet::App {
    const RUN: hermet::Consumer = hermet::Consumer::of("RUN", "jobs");
    app.consumer(RUN, move |_ctx, _job: u32| { let prefix = prefix.clone(); async move { let _ = prefix; Ok(()) } })
}` },
  { name: "a binding of another kind is not a queue", ok: false, want: "`Email: BindingName<hermet::Queue>` is not satisfied", code: `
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
  ...["ServerIsland", "ServerIslandWithQuery", "ApiGet", "Download", "WebSocket"].map((type) => ({ name: `context::${type} does not go where \`&Deps\` is asked for`, ok: false, want: "expected `&Deps`, found `&", code: `
pub fn f(ctx: &hermet::context::${type}) -> &hermet::Deps {
    ctx
}` })),
  { name: "a site cannot name what the GET contexts hold", ok: false, want: "struct `GetDeps` is private", code: `
pub fn f(_: hermet::GetDeps) {}` },
];

const target = path.join(repo, "target");
for (const c of cases) {
  fs.writeFileSync(path.join(dir, "src/lib.rs"), c.code.trim() + "\n");
  const r = spawnSync("cargo", ["check", "--quiet", "--target", "wasm32-unknown-unknown", "--manifest-path", path.join(dir, "Cargo.toml")], {
    encoding: "utf8",
    // Without colours: the compiler's lines are compared as text (CI sets CARGO_TERM_COLOR=always)
    env: { ...process.env, CARGO_TARGET_DIR: target, CARGO_TERM_COLOR: "never" },
  });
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
