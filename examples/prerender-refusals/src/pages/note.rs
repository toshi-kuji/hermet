//! The pages that cannot be prerendered: a whole document (note.html), one that wires a Server Island in its template
//! (note_island.html), and a fragment (part.html) for the layout that wires one (components/layout.html).

use hermet::{context, BundledPageBody, PageBody, Result};

/// A whole document without Islands (the only_for page)
pub struct Note;
hermet::template!(Note, "pages/note.html");

/// A whole document whose template wires a Server Island, as a site would (`islands { … }`)
pub struct NoteWithIsland;
hermet::template!(NoteWithIsland, "pages/note_island.html", islands { "hello": crate::components::hello });

pub async fn load() -> Result<Option<Note>> {
    Ok(Some(Note))
}

async fn load_island(_ctx: context::BundledPage) -> Result<Option<NoteWithIsland>> {
    Ok(Some(NoteWithIsland))
}

/// A fragment without Islands, for the page whose layout has one
pub struct Part;
hermet::template!(Part, "pages/part.html");

pub async fn load_part() -> Result<Option<Part>> {
    Ok(Some(Part))
}

/// A `load` that exists only at build time, for a page that is rendered on request
#[hermet::build_time]
pub async fn load_built(mut ctx: context::BundledPage) -> Result<Option<Part>> {
    // `mut`, and used only here: the Worker's build, which has no body, must not warn about either
    let same = ctx;
    ctx = same;
    let _ = ctx.params();
    Ok(Some(Part))
}

/// Its view is a whole document, so the `PageBody` goes to `Page::at` as it is; its Island comes with the template
pub fn island_page() -> BundledPageBody<NoteWithIsland> {
    PageBody::bundled(load_island)
}
