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

    /// The sharing image for pages outside the book.
    pub fn og_image(self) -> &'static str {
        self.pick(
            "https://hermet.build/og-en.png",
            "https://hermet.build/og-ja.png",
        )
    }

    /// The text and illustration on the sharing image.
    pub fn og_alt(self) -> &'static str {
        self.pick(
            "Hermet — Build websites with Rust. A web framework for Cloudflare Workers. A black cat and a hermit crab sit beside a monitor showing a bookshop website.",
            "Hermet — RustでWebサイトを作る。Cloudflare Workers向けのWebフレームワーク。書店のサイトを映したモニターのそばに黒猫とヤドカリがいます。",
        )
    }

    /// The URL a page in this language links to for `path` (written without a language): the page in this language where
    /// there is one, else the English page.
    pub fn link(self, path: &str) -> Url {
        if TRANSLATED.contains(&path) {
            self.at(path)
        } else {
            Lang::En.at(path)
        }
    }

    /// The URL of the page at `path` in the other language, if it is written in both.
    pub fn other(self, path: &str) -> Option<Url> {
        TRANSLATED
            .contains(&path)
            .then(|| self.pick(Lang::Ja, Lang::En).at(path))
    }
}

/// The pages that are in Japanese too. The chapters of the guide are not here: each is in both languages (`pages::guide`).
/// `tests/languages.cjs` compares the links of the built pages with the files that were written.
const TRANSLATED: &[&str] = &["/", "/guide", "/faq", "/security", "/book/"];

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        // Every page becomes HTML at build time: the render program (src/bin/render.rs) walks this manifest and calls
        // each page's load for the URLs its `prerender` function lists
        // Each page is in both languages (TRANSLATED above)
        .page(Page::at("/", pages::home::load).prerender())
        .page(Page::at("/guide", pages::guide::index).prerender())
        // The list has each chapter in each language
        .page(
            Page::at("/guide/{chapter}", pages::guide::chapter)
                .prerender_each(pages::guide::chapter_paths),
        )
        .page(Page::at("/faq", pages::faq::load).prerender())
        .page(Page::at("/security", pages::security::load).prerender())
        .markdown(
            hermet::markdown!(".hermet/book")
                .at("/book/")
                .require_all_languages(),
            pages::book::page,
        )
}
