//! The site's components: everything that is not a page (the folder gives the role; plan chapter 15, D11).
//! The frame (Layout, with the header Server Island wired in its template), the rows of the list, and the Client
//! Islands (the search, and the field that carries the page to return to after login).

use hermet::{Closed, PageBody, PageMain, PageMarkup, Template, Url};

pub struct Layout {
    title: String,
    main: PageMarkup,
}
// The frame's Server Island (the header: login state, the CSV link), wired to its placeholder in layout.html
hermet::template!(Layout, "components/layout.html", islands { "header": crate::components::header::render });

/// What the view of a page that goes into the frame provides.
pub trait PageView: Template {
    fn title(&self) -> String;
}

/// The frame around a view: for pages (`framed`), and for the page a form shows again (`InvalidPage::in_layout`)
pub fn layout<V: PageView>(main: PageMain<V>) -> Layout {
    Layout {
        title: main.view().title(),
        main: main.into_markup(),
    }
}

/// Puts a page into the common frame (`.layout` also wires the frame's Island).
pub fn framed<V: PageView + 'static, K, D>(body: PageBody<V, K, D>) -> PageBody<Closed, K, D> {
    body.layout(layout)
}

/// One article in the list
pub struct ArticleRow {
    pub url: Url,
    pub title: String,
    pub summary: String,
    pub byline: String,
}
hermet::template!(ArticleRow, "components/article_row.html");

struct PagerLink {
    url: Url,
    label: &'static str,
}
hermet::template!(PagerLink, "components/pager_link.html");

pub mod header;
pub mod post_form;
pub mod review;
pub mod tag_listing;

/// Client Island "x-search": the keyword search. Hidden without JS (the full list stays). With JS it sends the words to
/// `GET /api/search?q=…` and shows the articles found, written with `textContent` into clones of a `<template>`.
pub struct SearchView;
hermet::template!(SearchView, "components/search.html");

/// Client Island: puts the page to return to after login into the form.
pub struct NextField {
    pub value: String,
}
hermet::template!(NextField, "components/next_field.html");
