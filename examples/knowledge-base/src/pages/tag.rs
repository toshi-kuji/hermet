//! The articles of one tag. The same HTML for everyone (Shared Renderer cache): the default view, newest first, page 1. The
//! page's query (`?sort=oldest`, `?page=2`) never reaches this Load; the Server Island wired below receives those two
//! names and replaces the listing when they ask for another view.
use hermet::{Markup, PageBody, Result, RouteParams, Shared};

use crate::{
    components::{framed, tag_listing, PageView},
    tags::{valid_tag, View},
};

pub struct TagView {
    tag: String,
    /// The default view, inside the Island's placeholder
    listing: Markup,
}
hermet::template!(TagView, "pages/tag.html", islands {
    "articles": crate::components::tag_listing::render with query("sort", "page"),
});

impl PageView for TagView {
    fn title(&self) -> String {
        format!("Tag: {}", self.tag)
    }
}

pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

/// An unknown tag, or a string that is not a tag, is a 404.
pub async fn load(shared: Shared, params: RouteParams) -> Result<Option<TagView>> {
    let tag = params.require("tag")?;
    if !valid_tag(tag) {
        return Ok(None);
    }
    let Some(listing) = tag_listing::listing(&shared, tag, View::DEFAULT).await? else { return Ok(None) };
    Ok(Some(TagView { tag: tag.to_string(), listing: Markup::of(&listing) }))
}
