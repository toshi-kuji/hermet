//! The components that pages share: the type of each one, bound to its HTML in this folder.
//! A part that only one page shows is with that page instead (`src/pages/home/step.html`, and its type in `home.rs`).

use hermet::{Markup, PageMain, PageMarkup, Template};

/// A Server Island has work of its own (its `render` function), so it has a `.rs` beside its HTML.
pub mod visit;

/// The shared layout: the document (`<head>`, `<body>`) that every page's HTML goes into.
/// `title` is the document's `<title>`, `main` is the page's HTML, and `footer` is the footer below, both already rendered.
pub struct Layout {
    title: String,
    main: PageMarkup,
    footer: Markup,
}
hermet::template!(Layout, "components/layout.html");

/// Puts a page's view into the layout with the given `<title>`. The manifest passes `layout("…")` to `.layout(…)`.
pub fn layout<V: Template>(title: impl Into<String>) -> impl Fn(PageMain<V>) -> Layout + 'static {
    let title = title.into();
    move |main: PageMain<V>| Layout {
        title: title.clone(),
        main: main.into_markup(),
        footer: Markup::of(&Footer),
    }
}

/// A plain component: HTML that is rendered into whatever uses it (here, the layout).
/// It takes no value, so the type has no fields.
pub struct Footer;
hermet::template!(Footer, "components/footer.html");

/// A Client Island: its HTML file has a `<script>`, which runs in the browser.
/// On the server it is rendered like a plain component (`Markup::of(&Counter)` in `home.rs`).
pub struct Counter;
hermet::template!(Counter, "components/counter.html");
