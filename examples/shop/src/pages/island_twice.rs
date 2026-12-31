//! A check page that is broken on purpose (2026-11-27): two whole documents composed one after the other,
//! `.map(first).map(second)`, and both wire "recent" in their template (`islands { … }`). Each `.map` adds the Islands of
//! the document it makes, so the page would run the recent Island (which writes the viewing history) twice: `.layout`
//! compares a page with its layout at build time, but not two `.map`s. The Gate stops it after the access decision and
//! before the Shared Renderer and any Island: a guest still gets the login page, a member not allowed 403, and an allowed member
//! 500 with nothing written. Other pages are served. tests/islands.cjs checks it in a running Worker.

use hermet::{context, BundledPageBody, Closed, PageBody, Result};

use crate::components::recent;

/// What Load returns: plain data
pub struct Twice {
    title: &'static str,
}

/// The first document: wires "recent"
pub struct IslandTwiceFirst {
    title: &'static str,
}
hermet::template!(IslandTwiceFirst, "pages/island_twice.html", islands { "recent": recent::render });

/// The second document, made from the first (closed) one: wires "recent" again
pub struct IslandTwiceSecond;
hermet::template!(IslandTwiceSecond, "pages/island_twice/second.html", islands { "recent": recent::render });

fn first(data: Twice) -> IslandTwiceFirst {
    IslandTwiceFirst { title: data.title }
}

fn second(_first: Closed) -> IslandTwiceSecond {
    IslandTwiceSecond
}

/// The mistake: both documents wire "recent".
pub fn page() -> BundledPageBody {
    PageBody::bundled(load).map(first).map(second)
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<Twice>> {
    Ok(Some(Twice {
        title: "Island registered twice",
    }))
}
