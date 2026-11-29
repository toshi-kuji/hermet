//! Check pages: a page's `load` function passed to `Page::at` as it is, with no `PageBody` (2026-11-25).
//! Their view is a whole document of its own (not the shop's layout), which is what a directly registered `load` must
//! return. tests/direct.cjs checks them in a running Worker: a `None` is a 404, and a `load` that takes `Member` is
//! rendered once per member type behind `only_for`.
//! `with_island` has a Server Island wired in its template (`islands { … }`; prototype, 2026-11-26): the manifest still
//! gets only the `load`, and the Island comes with the view.

use hermet::{BundledPageBody, GetDeps, Member, PageBody, Result, RouteParams, Session, Shared};

pub struct DirectView {
    check: &'static str,
    text: String,
}
hermet::template!(DirectView, "pages/direct_check.html");

/// `load(RouteParams) -> Result<Option<View>>`: only id 1 exists; anything else is `None`, a 404.
pub async fn by_id(params: RouteParams) -> Result<Option<DirectView>> {
    Ok(match params.get("id").as_deref() {
        Some("1") => Some(DirectView { check: "by-id", text: "direct page 1".to_string() }),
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
