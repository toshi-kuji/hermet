//! The site's components: everything that is not a page (the folder gives the role; plan chapter 15, D11).
//!
//! - Shared Renderer components (the first half of this file): the common frame (Layout), badges, and the product link that two
//!   Islands list. No per-user data of their own; they go into whatever renders them. The frame is a site component, not a Hermet mechanism (plan chapter 5, 9.1, D23).
//! - Server Islands (the modules in the second half: cart, header, ...): they render per-user data in the Gate. What makes
//!   a component a Server Island is not its file name but being wired in a template's `islands { … }` (the page's or
//!   the layout's).
//! - Client JS: a `<script>` in a component's HTML (buy.html, cart.html, ...) is taken out by the build and served to every
//!   page as a public asset, so it holds nothing secret.
//!
//! A page's Load returns only its own view. The page's `page()` puts it in the frame with `framed(...)`, which uses
//! `.layout`: the page's Islands come with its view and the header Island with `Layout` (`layout` is private).
//! The site decides what to pass to the frame (currently only the title) with `PageView` below.

use hermet::{Closed, Markup, PageBody, PageMain, PageMarkup, Template};

pub struct Layout {
    title: String,
    main: PageMarkup,
}
// The frame's Server Island (the header), wired to its placeholder in layout.html (prototype)
hermet::template!(Layout, "components/layout.html", islands { "header": crate::components::header::render });

/// What a framed page's view provides. Add more here when needed (OGP and so on).
pub trait PageView: Template {
    fn title(&self) -> String;
}

/// Puts a view in the common frame: for pages (`framed`), and for the page a form shows again (`InvalidPage::in_layout`).
/// `.layout` gives the view as a `PageMain`: its title is read from it, and `into_markup` renders it as the main content
/// (`Markup::of` refuses a view with Server Island placeholders, such as the product page's).
pub fn layout<V: PageView>(main: PageMain<V>) -> Layout {
    Layout {
        title: main.view().title(),
        main: main.into_markup(),
    }
}

/// Puts a page in the common frame. The page's Islands come with its view (its template's `islands { … }`) and the
/// frame's (the header) with `Layout` (`islands { … }` above): `.layout` wires both.
pub fn framed<V: PageView + 'static, K, D>(body: PageBody<V, K, D>) -> PageBody<Closed, K, D> {
    body.layout(layout)
}

/// Product badges (new, sold out). The branching is in Rust, which lists row templates (option A in plan 10.2).
pub struct Badge {
    kind: &'static str,
    label: &'static str,
}
hermet::template!(Badge, "components/badge.html");

pub fn badges(p: &crate::catalog::Product) -> Markup {
    let mut list = Vec::new();
    if p.new {
        list.push(Badge {
            kind: "new",
            label: "New",
        });
    }
    if !p.in_stock {
        list.push(Badge {
            kind: "soldout",
            label: "Sold out",
        });
    }
    Markup::each(list)
}

/// A product as one line of a list: used by two Server Islands (recommend and recent), so it is shared and lives
/// directly in components/.
pub struct ProductLink {
    pub url: hermet::Url,
    pub name: String,
    pub price: String,
}
hermet::template!(ProductLink, "components/product_link.html");

// ---- Server Islands (wired in the templates' islands { … }) and the views of components with client JS ----

pub mod cart;
pub mod cart_detail;
pub mod header;

/// Client Island "counter". The HTML and JS are in counter.html; Rust holds only the view type (plan 10.1).
pub struct CounterView {
    pub label: &'static str,
}
hermet::template!(CounterView, "components/counter.html");

/// Client Island: puts the page to return to after login into the form.
pub struct NextField {
    pub value: String,
}
hermet::template!(NextField, "components/next_field.html");

/// Client Island: builds a table of contents from the headings of the product details. Light DOM (no DSD; plan chapter 9, D35).
pub struct Toc;
hermet::template!(Toc, "components/toc.html");

pub mod recent;
pub mod recommend;

/// Client Island: "Add to cart". Placed on the product page (Shared Renderer) when the product is in stock.
/// With JS, it sends through the JSON API without reloading the page (plan 9.1). The HTML and JS are in buy.html.
pub struct BuyForm {
    pub id: String,
    pub counter: hermet::Markup,
}
hermet::template!(BuyForm, "components/buy.html");
