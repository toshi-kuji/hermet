//! The pages that cannot be prerendered: a whole document (note.html), and one that wires a Server Island in its template
//! (note_island.html).

#[cfg(target_arch = "wasm32")]
use hermet::{BundledPageBody, PageBody, Result, RouteParams};

/// A whole document without Islands (the only_for page)
pub struct Note;
hermet::template!(Note, "pages/note.html");

/// A whole document whose template wires a Server Island, as a site would (`islands { … }`)
pub struct NoteWithIsland;
#[cfg(target_arch = "wasm32")]
hermet::template!(NoteWithIsland, "pages/note_island.html", islands { "hello": crate::components::hello });

#[cfg(target_arch = "wasm32")]
pub async fn load(_params: RouteParams) -> Result<Option<Note>> {
    Ok(Some(Note))
}

#[cfg(target_arch = "wasm32")]
async fn load_island(_params: RouteParams) -> Result<Option<NoteWithIsland>> {
    Ok(Some(NoteWithIsland))
}

/// Its view is a whole document, so the `PageBody` goes to `Page::at` as it is; its Island comes with the template
#[cfg(target_arch = "wasm32")]
pub fn island_page() -> BundledPageBody<NoteWithIsland> {
    PageBody::bundled(load_island)
}
