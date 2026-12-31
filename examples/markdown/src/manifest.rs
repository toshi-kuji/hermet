//! The App manifest (plan 5.4).

use hermet::{App, Page};

use crate::pages;

pub fn app() -> App {
    App::new(hermet::generated!())
        // A page that is not from Markdown: an HTML file of the site, generated at build time like the rest
        .page(Page::at("/", hermet::html!("pages/home.html")).prerender())
        // Markdown files alone. hermet::markdown::page is Hermet's standard page: each file of content/notes/ is put
        // in the standard layout, with the standard CSS. content/notes/index.md is /notes/, and
        // content/notes/topics/layers.md is /notes/topics/layers/
        .markdown(
            hermet::markdown!("content/notes").at("/notes/"),
            hermet::markdown::page,
        )
        // The standard page again, in a folder that has a layout.html (the HTML around the content) and a style.css
        // (the CSS of the folder's pages) at its root
        .markdown(
            hermet::markdown!("content/blog").at("/blog/"),
            hermet::markdown::page,
        )
        // A page function of the site's own: the render program converts each file of content/docs/ and gives it to
        // doc::page, which puts it in the site's template. The style.css of the folder applies to these pages too.
        // In the Worker none of these lines keeps anything: a URL that was not generated gets 404 from the Gate
        .markdown(
            hermet::markdown!("content/docs").at("/docs/"),
            pages::doc::page,
        )
}
