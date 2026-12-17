//! Check pages: a page's `load` function passed to `Page::at` as it is, with no `PageBody` (2026-11-25).
//! Their view is a whole document of its own (not the shop's layout), which is what a directly registered `load` must
//! return. tests/direct.cjs checks them in a running Worker: a `None` is a 404, and a `load` that takes `Member` is
//! rendered once per member type behind `only_for`.
//! `with_island` has a Server Island wired in its template (`islands { … }`; prototype, 2026-11-26): the manifest still
//! gets only the `load`, and the Island comes with the view.
//! The `context_*` functions take one context value (`hermet::context`, #316 and #317) in place of the arguments, beside
//! the functions above: the two forms in one manifest, and in one template's `islands { … }`.

use hermet::{context, BundledPageBody, GetDeps, Member, PageBody, Result, RouteParams, Session, Shared};

pub struct DirectView {
    check: &'static str,
    text: String,
}
hermet::template!(DirectView, "pages/direct_check.html");

/// `load(RouteParams) -> Result<Option<View>>`: only id 1 exists; anything else is `None`, a 404.
pub async fn by_id(params: RouteParams) -> Result<Option<DirectView>> {
    Ok(match params.require("id")? {
        "1" => Some(DirectView { check: "by-id", text: "direct page 1".to_string() }),
        _ => None,
    })
}

/// `load(Member) -> Result<View>`: one Renderer per member type.
pub async fn for_member(member: Member) -> Result<DirectView> {
    Ok(DirectView { check: "member", text: format!("member type: {}", member.name()) })
}

/// A whole document with a Server Island: the page owns it in its template's `islands { … }`.
pub struct DirectIslandView {
    text: &'static str,
}
hermet::template!(DirectIslandView, "pages/direct_island.html", islands { "direct-island": island });

/// Plain data, not a template: what a Load may return when `.map` turns it into the page's document.
pub struct PlainData {
    text: &'static str,
}

pub async fn plain_data(_params: RouteParams) -> Result<Option<PlainData>> {
    Ok(Some(PlainData { text: "plain data mapped to a document" }))
}

/// A Load returning plain data, put into a whole document with `.map`: the document's Island comes with it.
pub fn plain_data_page() -> BundledPageBody {
    PageBody::bundled(plain_data).map(|data: PlainData| DirectIslandView { text: data.text })
}

/// `load() -> Result<View>`, registered directly: the Island wired in the view's template comes with it.
pub async fn with_island() -> Result<DirectIslandView> {
    Ok(DirectIslandView { text: "direct page with an Island" })
}

pub struct DirectIsland;
hermet::template!(DirectIsland, "components/direct_island.html");

async fn island(_deps: GetDeps, _session: Option<Session>, _params: RouteParams) -> Result<DirectIsland> {
    Ok(DirectIsland)
}

/// `load(Shared, Member) -> Result<View>`: the same, for a load that also takes the shared data.
pub async fn for_member_with_shared(_shared: Shared, member: Member) -> Result<DirectView> {
    Ok(DirectView { check: "member-shared", text: format!("member type: {}", member.name()) })
}

/// `load(context::Page)`: the route's values from `ctx.params()`, and `ctx.shared()` is there.
pub async fn context_page(ctx: context::Page) -> Result<Option<DirectView>> {
    let _shared: &Shared = ctx.shared();
    Ok(match ctx.params().require("id")? {
        "1" => Some(DirectView { check: "context-page", text: "context page 1".to_string() }),
        _ => None,
    })
}

/// `load(context::BundledPage)`: no `shared()`, so the page can be cached until the next deploy.
pub async fn context_bundled(ctx: context::BundledPage) -> Result<DirectView> {
    Ok(DirectView { check: "context-bundled", text: format!("bundled page {}", ctx.params().require("id")?) })
}

/// `load(context::MemberPage)` behind `only_for`: one Renderer per member type.
pub async fn context_member(ctx: context::MemberPage) -> Result<DirectView> {
    let _shared: &Shared = ctx.shared();
    Ok(DirectView { check: "context-member", text: format!("member type: {}", ctx.member().name()) })
}

/// `load(context::BundledMemberPage)` behind `only_for`.
pub async fn context_bundled_member(ctx: context::BundledMemberPage) -> Result<DirectView> {
    Ok(DirectView { check: "context-bundled-member", text: format!("member type: {}", ctx.member().name()) })
}

/// Three Islands in one template: one written with the arguments, one with `context::ServerIsland`, and one with
/// `context::ServerIsland<context::WithQuery>`.
pub struct ContextIslandView {
    text: String,
}
hermet::template!(ContextIslandView, "pages/context_island.html", islands {
    "arguments": island_with_arguments,
    "context": island_with_context,
    "context-query": island_with_query with query("sort"),
});

/// What each Island returns.
pub struct ContextCheck {
    check: &'static str,
    text: String,
}
hermet::template!(ContextCheck, "components/context_check.html");

/// `load(context::BundledPage)` with the three Islands.
pub async fn context_islands(ctx: context::BundledPage) -> Result<ContextIslandView> {
    Ok(ContextIslandView { text: format!("context islands {}", ctx.params().require("id")?) })
}

async fn island_with_arguments(_deps: GetDeps, session: Option<Session>, params: RouteParams) -> Result<ContextCheck> {
    let who = session.map_or("guest".to_string(), |s| s.member.name().to_string());
    Ok(ContextCheck { check: "arguments", text: format!("{who} on {}", params.require("id")?) })
}

async fn island_with_context(ctx: context::ServerIsland) -> Result<ContextCheck> {
    let who = ctx.session().map_or("guest".to_string(), |s| s.member.name().to_string());
    // A cookie of the request, read through the context as through GetDeps (tests/direct.cjs sends `check=on`)
    let cookie = ctx.cookie("check").unwrap_or_else(|| "none".to_string());
    // `ctx.shared()` is made once, on the first call, and every later call in this Island gives the same value
    let shared = if std::ptr::eq(ctx.shared(), ctx.shared()) { "one" } else { "two" };
    Ok(ContextCheck { check: "context", text: format!("{who} on {}, cookie {cookie}, shared {shared}", ctx.params().require("id")?) })
}

async fn island_with_query(ctx: context::ServerIsland<context::WithQuery>) -> Result<Option<ContextCheck>> {
    // Only the declared name (`sort`) is in the query: tests/direct.cjs also sends `utm_source`, which must not arrive
    let undeclared = ctx.query().get("utm_source").unwrap_or("none");
    Ok(ctx.query().get("sort").map(|sort| ContextCheck { check: "context-query", text: format!("sort: {sort}, utm_source: {undeclared}") }))
}
