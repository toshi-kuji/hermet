//! The components of this sample: the layout of the pages that are in one, and a Client Island.

use hermet::{PageMain, PageMarkup, Template};

/// The layout of `/framed` (generated at build time) and `/on-request` (rendered by the Worker). It has no Server Island:
/// a generated page cannot have one.
pub struct Layout {
    main: PageMarkup,
}
hermet::template!(Layout, "components/layout.html");

/// Puts a page's view in the layout. The manifest gives this function to `.layout(…)` after `Page::at(…)`.
pub fn layout<V: Template>(main: PageMain<V>) -> Layout {
    Layout {
        main: main.into_markup(),
    }
}

/// Client Island "greet": a button that writes a greeting next to itself in the browser (the HTML and JS are in
/// greet.html; Rust holds only the view type). Its JS is served from Static Assets like any Client Island's.
pub struct GreetView {
    pub label: &'static str,
}
hermet::template!(GreetView, "components/greet.html");
