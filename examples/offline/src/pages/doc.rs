//! Two pages generated at build time (`Page::prerender_each`): `/docs/a/` and `/docs/b/`. Each has a text in the site's font,
//! an image of `static/`, an image of `public/` (another one in its `srcset`), and a Client Island whose JS is loaded later.

use hermet::{context, Markup, Result, Url};

use crate::components::NoteView;

pub struct Doc {
    title: &'static str,
    /// tests/offline.cjs changes this word to make a deploy with another page
    edition: &'static str,
    mark: Url,
    note: Markup,
}
hermet::template!(Doc, "pages/doc.html");

/// The URLs to generate: passed to `Page::prerender_each` in the manifest
pub fn paths() -> Vec<String> {
    vec!["/docs/a/".to_string(), "/docs/b/".to_string()]
}

pub async fn load(ctx: context::BundledPage) -> Result<Option<Doc>> {
    let title = match ctx.params().require("name")? {
        "a" => "Document A",
        "b" => "Document B",
        _ => return Ok(None),
    };
    let note = Markup::of(&NoteView {
        label: "Show the note",
        text: "This text was shown by JS that loaded when the button was first reached.",
    });
    Ok(Some(Doc {
        title,
        edition: "edition one",
        mark: hermet::static_url!("img/mark.png"),
        note,
    }))
}
