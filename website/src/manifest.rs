//! The App manifest: the site's entry points.

use hermet::{App, Page};

use crate::pages;

#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        // Every page becomes HTML at build time: the render program (src/bin/render.rs) walks this manifest and calls
        // each page's load for the URLs its `prerender` function lists
        .page(Page::at("/", pages::home::load).prerender().unlocalized())
        .page(Page::at("/guide", pages::guide::index).prerender().unlocalized())
        .page(
            Page::at("/guide/{chapter}", pages::guide::chapter)
                .prerender_each(pages::guide::chapter_paths)
                .unlocalized(),
        )
        .page(Page::at("/faq", pages::faq::load).prerender().unlocalized())
        .page(Page::at("/security", pages::security::load).prerender().unlocalized())
        .markdown(
            hermet::markdown!(".hermet/book").at("/book/").require_all_languages(),
            pages::book::page,
        )
}
