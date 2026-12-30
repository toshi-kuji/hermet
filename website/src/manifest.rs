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

    /// A link to `path` (written without a language) from a page in this language.
    pub fn link(self, path: &str) -> Link {
        self.link_if(path, TRANSLATED.contains(&path))
    }

    /// As [`Lang::link`], for a page that says itself whether it is written in this language (a chapter of the guide).
    pub fn link_if(self, path: &str, translated: bool) -> Link {
        match self {
            Lang::En => Link { href: Lang::En.at(path), english_only: false },
            Lang::Ja if translated => Link { href: Lang::Ja.at(path), english_only: false },
            Lang::Ja => Link { href: Lang::En.at(path), english_only: true },
        }
    }

    /// The URL of the page at `path` in the other language, if it is written in both.
    pub fn other(self, path: &str) -> Option<Url> {
        TRANSLATED.contains(&path).then(|| self.pick(Lang::Ja, Lang::En).at(path))
    }
}

/// Where a link goes: the page in the reader's language, or the English page where there is no other.
pub struct Link {
    pub href: Url,
    /// The reader's language is Japanese and the page is in English only: the words of the link say so.
    pub english_only: bool,
}

impl Link {
    pub fn label(&self, words: &str) -> String {
        if self.english_only {
            format!("{words}（英語）")
        } else {
            words.to_string()
        }
    }
}

/// The pages that are in Japanese too. The chapters of the guide have a list of their own (`pages::guide::JAPANESE`).
/// `tests/languages.cjs` compares the links of the built pages with the files that were written.
const TRANSLATED: &[&str] = &["/book/"];

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        // Every page becomes HTML at build time: the render program (src/bin/render.rs) walks this manifest and calls
        // each page's load for the URLs its `prerender` function lists
        // .unlocalized(): in English only, at its one path. To publish a page in Japanese, take it away and add the path
        // to TRANSLATED
        .page(Page::at("/", pages::home::load).prerender().unlocalized())
        .page(Page::at("/guide", pages::guide::index).prerender().unlocalized())
        // The list has each chapter in the languages it is written in
        .page(Page::at("/guide/{chapter}", pages::guide::chapter).prerender_each(pages::guide::chapter_paths))
        .page(Page::at("/faq", pages::faq::load).prerender().unlocalized())
        .page(Page::at("/security", pages::security::load).prerender().unlocalized())
        .markdown(
            hermet::markdown!(".hermet/book").at("/book/").require_all_languages(),
            pages::book::page,
        )
}
