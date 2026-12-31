//! The site's components: everything that is not a page (the folder gives the role; plan chapter 15, D11).
//! Shared Renderer components come first (the common frame, Layout, is a site component, not a Hermet mechanism: plan chapter 5, 9.1, D23),
//! then the Server Islands (header, favorite, my_favorites: wired in the templates' `islands { … }` of the layout and the pages) and client JS.

use hermet::{Closed, PageBody, PageMain, PageMarkup, Template, Url};

pub struct Layout {
    title: String,
    main: PageMarkup,
    /// The public image (static/img/mark.png). A path with a hash in the name (plan 11.2)
    mark: Url,
}
// The frame's Server Island (the header), wired to its placeholder in layout.html
hermet::template!(Layout, "components/layout.html", islands { "header": crate::components::header::render });

/// What the view of a page that goes into the frame provides.
pub trait PageView: Template {
    fn title(&self) -> String;
}

/// `.layout` gives the view as a `PageMain`: its title is read from it, and `into_markup` renders it as the main content
/// (`Markup::of` refuses a view with Server Island placeholders, such as the article's favorite).
pub fn layout<V: PageView>(main: PageMain<V>) -> Layout {
    Layout {
        title: main.view().title(),
        main: main.into_markup(),
        mark: hermet::static_url!("img/mark.png"),
    }
}

/// Puts a page into the common frame. `.layout` wires the page's Islands (its view's template's `islands { … }`) and the
/// frame's (the header, in `Layout`'s). `.map` would wire only the frame's, and a page's own Island would be lost.
pub fn framed<V: PageView + 'static, K, D>(body: PageBody<V, K, D>) -> PageBody<Closed, K, D> {
    body.layout(layout)
}

/// One row of a list (a link and a note).
pub struct LinkRow {
    pub url: Url,
    pub label: String,
    pub note: String,
}
hermet::template!(LinkRow, "components/link_row.html");

// ---- Server Islands (wired in the templates' islands { … }) and the views of components with client JS ----

pub mod favorite;
pub mod header;
pub mod my_favorites;

/// Client Island: puts the page to return to after login into the form.
pub struct NextField {
    pub value: String,
}
hermet::template!(NextField, "components/next_field.html");
