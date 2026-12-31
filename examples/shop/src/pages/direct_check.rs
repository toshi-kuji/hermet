//! Check pages: a page's `load` function passed to `Page::at` as it is, with no `PageBody` (2026-11-25).
//! Their view is a whole document of its own (not the shop's layout), which is what a directly registered `load` must
//! return. tests/direct.mjs checks them in a running Worker: a `None` is a 404, and a `load` that takes a context with
//! `member()` is rendered once per member type behind `only_for`.
//! `with_island` has a Server Island wired in its template (`islands { … }`; prototype, 2026-11-26): the manifest still
//! gets only the `load`, and the Island comes with the view.
//! The `context_*` functions are the four contexts of a page (`hermet::context`), and the two of a Server Island in one
//! template's `islands { … }`.

use hermet::{context, BundledPageBody, PageBody, Result, Shared};

pub struct DirectView {
    check: &'static str,
    text: String,
}
hermet::template!(DirectView, "pages/direct_check.html");

/// `load(context::BundledPage) -> Result<Option<View>>`, cached for a time: only id 1 exists; anything else is `None`, a 404.
pub async fn by_id(ctx: context::BundledPage) -> Result<Option<DirectView>> {
    Ok(match ctx.params().require("id")? {
        "1" => Some(DirectView {
            check: "by-id",
            text: "direct page 1".to_string(),
        }),
        _ => None,
    })
}

/// `load(context::BundledMemberPage) -> Result<View>`, cached for a time: one Shared Renderer per member type.
pub async fn for_member(ctx: context::BundledMemberPage) -> Result<DirectView> {
    Ok(DirectView {
        check: "member",
        text: format!("member type: {}", ctx.member().name()),
    })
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

pub async fn plain_data(_ctx: context::BundledPage) -> Result<Option<PlainData>> {
    Ok(Some(PlainData {
        text: "plain data mapped to a document",
    }))
}

/// A Load returning plain data, put into a whole document with `.map`: the document's Island comes with it.
pub fn plain_data_page() -> BundledPageBody {
    PageBody::bundled(plain_data).map(|data: PlainData| DirectIslandView { text: data.text })
}

/// `load() -> Result<View>`, registered directly: the Island wired in the view's template comes with it.
pub async fn with_island() -> Result<DirectIslandView> {
    Ok(DirectIslandView {
        text: "direct page with an Island",
    })
}

pub struct DirectIsland;
hermet::template!(DirectIsland, "components/direct_island.html");

async fn island(_ctx: context::ServerIsland) -> Result<DirectIsland> {
    Ok(DirectIsland)
}

/// `load(context::Page)`: the route's values from `ctx.params()`, and `ctx.shared()` is there.
pub async fn context_page(ctx: context::Page) -> Result<Option<DirectView>> {
    let _shared: &Shared = ctx.shared();
    Ok(match ctx.params().require("id")? {
        "1" => Some(DirectView {
            check: "context-page",
            text: "context page 1".to_string(),
        }),
        _ => None,
    })
}

/// `load(context::BundledPage)`: no `shared()`, so the page can be cached until the next deploy.
pub async fn context_bundled(ctx: context::BundledPage) -> Result<DirectView> {
    Ok(DirectView {
        check: "context-bundled",
        text: format!("bundled page {}", ctx.params().require("id")?),
    })
}

/// `load(context::MemberPage)` behind `only_for`: one Shared Renderer per member type.
pub async fn context_member(ctx: context::MemberPage) -> Result<DirectView> {
    let _shared: &Shared = ctx.shared();
    Ok(DirectView {
        check: "context-member",
        text: format!("member type: {}", ctx.member().name()),
    })
}

/// `load(context::BundledMemberPage)` behind `only_for`.
pub async fn context_bundled_member(ctx: context::BundledMemberPage) -> Result<DirectView> {
    Ok(DirectView {
        check: "context-bundled-member",
        text: format!("member type: {}", ctx.member().name()),
    })
}

/// Two Islands in one template: one with `context::ServerIsland`, and one with `context::ServerIslandWithQuery`.
pub struct ContextIslandView {
    text: String,
}
hermet::template!(ContextIslandView, "pages/context_island.html", islands {
    "context": island_with_context,
    "context-query": island_with_query with query("sort"),
});

/// What each Island returns.
pub struct ContextCheck {
    check: &'static str,
    text: String,
}
hermet::template!(ContextCheck, "components/context_check.html");

/// `load(context::BundledPage)` with the two Islands.
pub async fn context_islands(ctx: context::BundledPage) -> Result<ContextIslandView> {
    Ok(ContextIslandView {
        text: format!("context islands {}", ctx.params().require("id")?),
    })
}

async fn island_with_context(ctx: context::ServerIsland) -> Result<ContextCheck> {
    let who = ctx
        .session()
        .map_or("guest".to_string(), |s| s.member.name().to_string());
    // A cookie of the request, read through the context (tests/direct.mjs sends `check=on`)
    let cookie = ctx.cookie("check").unwrap_or_else(|| "none".to_string());
    // `ctx.shared()` is made once, on the first call, and every later call in this Island gives the same value
    let shared = if std::ptr::eq(ctx.shared(), ctx.shared()) {
        "one"
    } else {
        "two"
    };
    Ok(ContextCheck {
        check: "context",
        text: format!(
            "{who} on {}, cookie {cookie}, shared {shared}",
            ctx.params().require("id")?
        ),
    })
}

async fn island_with_query(ctx: context::ServerIslandWithQuery) -> Result<Option<ContextCheck>> {
    // Only the declared name (`sort`) is in the query: tests/direct.mjs also sends `utm_source`, which must not arrive
    let undeclared = ctx.query().get("utm_source").unwrap_or("none");
    Ok(ctx.query().get("sort").map(|sort| ContextCheck {
        check: "context-query",
        text: format!("sort: {sort}, utm_source: {undeclared}"),
    }))
}
