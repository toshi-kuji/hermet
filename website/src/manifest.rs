//! The App manifest: the site's entry points.

use hermet::{App, Page, Url};

use crate::pages;

#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

impl Lang {
    /// The words of a page or a component in this language. Both are written at every call, side by side.
    pub fn pick<T>(self, en: T, ja: T) -> T {
        match self {
            Lang::En => en,
            Lang::Ja => ja,
        }
    }

    /// The URL of `path` (written without a language) in this language: `/book/` is `/ja/book/` in Japanese.
    pub fn at(self, path: &str) -> Url {
        self.url(&Lang::path(path).expect("a path without a language"))
    }

    /// The link to the README, which is in English only.
    pub fn docs(self) -> &'static str {
        self.pick("Docs", "Docs（英語）")
    }

    /// `og:locale`
    pub fn og_locale(self) -> &'static str {
        self.pick("en_US", "ja_JP")
    }

    /// `og:image:alt` of og.png, the sharing image of the pages outside the book.
    pub fn og_alt(self) -> &'static str {
        self.pick(
            "Hermet: Shared HTML. Personal islands. A Rust web framework for Cloudflare Workers.",
            "Hermet: Shared HTML. Personal islands. Cloudflare Workers向けのRust製Webフレームワーク",
        )
    }

    /// The URL a page in this language links to for `path` (written without a language): the page in this language where
    /// there is one, else the English page.
    pub fn link(self, path: &str) -> Url {
        self.link_if(path, TRANSLATED.contains(&path))
    }

    /// As [`Lang::link`], for a page that says itself whether it is written in this language (a chapter of the guide).
    pub fn link_if(self, path: &str, translated: bool) -> Url {
        if translated { self.at(path) } else { Lang::En.at(path) }
    }

    /// The URL of the page at `path` in the other language, if it is written in both.
    pub fn other(self, path: &str) -> Option<Url> {
        TRANSLATED.contains(&path).then(|| self.pick(Lang::Ja, Lang::En).at(path))
    }
}

/// The pages that are in Japanese too. The chapters of the guide have a list of their own (`pages::guide::JAPANESE`).
/// `tests/languages.cjs` compares the links of the built pages with the files that were written.
const TRANSLATED: &[&str] = &["/", "/guide", "/faq", "/security", "/book/"];

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        // Every page becomes HTML at build time: the render program (src/bin/render.rs) walks this manifest and calls
        // each page's load for the URLs its `prerender` function lists
        // Each page is in both languages. A new page that is in English only takes .unlocalized(), and is not in TRANSLATED
        .page(Page::at("/", pages::home::load).prerender())
        .page(Page::at("/guide", pages::guide::index).prerender())
        // The list has each chapter in the languages it is written in
        .page(Page::at("/guide/{chapter}", pages::guide::chapter).prerender_each(pages::guide::chapter_paths))
        .page(Page::at("/faq", pages::faq::load).prerender())
        .page(Page::at("/security", pages::security::load).prerender())
        .markdown(
            hermet::markdown!(".hermet/book").at("/book/").require_all_languages(),
            pages::book::page,
        )
}
