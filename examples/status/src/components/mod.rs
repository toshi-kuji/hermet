//! The site's shared components: the common frame (`Layout`) around every page.
//!
//! Each page's `Load` returns only its own view. The page's `page()` wraps it in `framed(...)`, which uses
//! `PageBody::layout` so both native prerendering (`src/bin/render.rs`) and Worker rendering share the same frame.

use hermet::{Closed, PageBody, PageMain, PageMarkup, Template};

pub struct Layout {
    title: String,
    main: PageMarkup,
}
hermet::template!(Layout, "components/layout.html");

/// What a framed page's view provides.
pub trait PageView: Template {
    fn title(&self) -> String;
}

/// Wraps a page view in the common frame: used by [`framed`] and directly by prerendered pages (`Page::layout`)
/// so their templates stay out of the Worker's Wasm.
pub fn layout<V: PageView>(main: PageMain<V>) -> Layout {
    Layout { title: main.view().title(), main: main.into_markup() }
}

/// Puts a page in the common frame.
pub fn framed<V: PageView + 'static, K, D>(body: PageBody<V, K, D>) -> PageBody<Closed, K, D> {
    body.layout(layout)
}
