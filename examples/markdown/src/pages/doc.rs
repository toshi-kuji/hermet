//! The template of every page of `content/docs` (`App::markdown` in the manifest, with this file's `page`): the title
//! and the description in `<head>`, a navigation made from the folder's list of pages, the converted body, and links
//! to the pages before and after.

use hermet::{MarkdownEntry, MarkdownPage, Markup, Url};

pub struct Doc {
    title: String,
    description: String,
    nav: Markup,
    body: Markup,
    turn: Markup,
}
hermet::template!(Doc, "pages/doc.html");

/// One link of the navigation. `current` is the value of `aria-current`: `page` on the page being read
pub struct NavItem {
    href: Url,
    title: String,
    current: &'static str,
}
hermet::template!(NavItem, "pages/nav_item.html");

/// The link to the page before or after
pub struct Turn {
    href: Url,
    rel: &'static str,
    label: &'static str,
    title: String,
}
hermet::template!(Turn, "pages/turn.html");

/// Puts a page of the folder in the template. The render program calls it once for each file, at build time.
pub fn page(page: &MarkdownPage) -> Doc {
    let nav = Markup::each(page.pages().iter().map(|entry| NavItem {
        href: href(entry),
        title: entry.title().to_string(),
        current: if entry.url() == page.url() {
            "page"
        } else {
            "false"
        },
    }));
    let turn = [
        (page.previous(), "prev", "Previous:"),
        (page.next(), "next", "Next:"),
    ]
    .into_iter()
    .filter_map(|(entry, rel, label)| {
        entry.map(|entry| Turn {
            href: href(entry),
            rel,
            label,
            title: entry.title().to_string(),
        })
    });
    Doc {
        title: page.title().to_string(),
        description: page
            .description()
            .unwrap_or("A page of the Hermet Markdown sample")
            .to_string(),
        nav,
        body: page
            .body_with_images(|src| {
                (src == "/images/diagram-wide.svg").then(|| {
                    hermet::markdown::Image::new(800, 400)
                        .small(640, "/images/diagram-small.svg", 320, 200)
                        .lazy()
                })
            })
            .expect("valid sample image dimensions and sources"),
        turn: Markup::each(turn),
    }
}

fn href(entry: &MarkdownEntry) -> Url {
    Url::local(entry.url()).expect("the URL of a page of the folder is a path of the site")
}
