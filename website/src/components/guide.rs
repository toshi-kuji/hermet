//! The parts of the getting-started guide (`/guide`, `/guide/{chapter}`): its contents, the links between chapters, and
//! one template per chapter. A chapter's text in English is the HTML file itself; none of them takes a value. Its Japanese
//! is made from that file (`translation.rs`).

#[cfg(not(target_arch = "wasm32"))]
pub mod translation;

use hermet::{Markup, Url};

use crate::manifest::Lang;

/// The guide header searches the same chapter links as the contents.
pub struct Search {
    search: &'static str,
    close: &'static str,
    none: &'static str,
    found_one: &'static str,
    found: &'static str,
}
hermet::template!(Search, "components/guide/search.html");

impl Search {
    pub fn new(lang: Lang) -> Self {
        Self {
            search: lang.pick("Search the guide", "章のタイトルを検索"),
            close: lang.pick("Close", "閉じる"),
            none: lang.pick(
                "No pages match \"{query}\".",
                "「{query}」に一致する章はありません。",
            ),
            found_one: lang.pick("1 result for \"{query}\".", "「{query}」の検索結果: 1件"),
            found: lang.pick(
                "{n} results for \"{query}\".",
                "「{query}」の検索結果: {n}件",
            ),
        }
    }
}

/// One group of the contents ("The big picture", …) and its chapters.
pub struct TocGroup {
    pub name: &'static str,
    pub items: Markup,
}
hermet::template!(TocGroup, "components/guide/toc_group.html");

/// One chapter in the contents. `current` is the value of `aria-current`: `"page"` or `"false"`.
pub struct TocItem {
    pub href: Url,
    pub title: &'static str,
    pub current: &'static str,
}
hermet::template!(TocItem, "components/guide/toc_item.html");

/// The link to the chapter before or after the one being read. `to` is `"previous"` or `"next"`.
pub struct PagerLink {
    pub href: Url,
    pub to: &'static str,
    pub label: &'static str,
    pub title: &'static str,
}
hermet::template!(PagerLink, "components/guide/pager_link.html");

/// The right-hand list of headings on longer chapters.
pub struct Outline {
    pub title: &'static str,
    pub links: Markup,
}
hermet::template!(Outline, "components/guide/outline.html");

pub struct OutlineLink {
    pub level: &'static str,
    pub href: Url,
    pub title: String,
}
hermet::template!(OutlineLink, "components/guide/outline_link.html");

// The chapters, in the order of `pages::guide::CHAPTERS`
pub struct About;
hermet::template!(About, "components/guide/chapters/about.html");
pub struct What;
hermet::template!(What, "components/guide/chapters/what.html");
pub struct How;
hermet::template!(How, "components/guide/chapters/how.html");
pub struct State;
hermet::template!(State, "components/guide/chapters/state.html");
pub struct Philosophy;
hermet::template!(Philosophy, "components/guide/chapters/philosophy.html");
pub struct Setup;
hermet::template!(Setup, "components/guide/chapters/setup.html");
pub struct First;
hermet::template!(First, "components/guide/chapters/first.html");
pub struct Pages;
hermet::template!(Pages, "components/guide/chapters/pages.html");
pub struct Components;
hermet::template!(Components, "components/guide/chapters/components.html");
pub struct Styles;
hermet::template!(Styles, "components/guide/chapters/styles.html");
pub struct Server;
hermet::template!(Server, "components/guide/chapters/server.html");
pub struct Client;
hermet::template!(Client, "components/guide/chapters/client.html");
pub struct Parts;
hermet::template!(Parts, "components/guide/chapters/parts.html");
pub struct Forms;
hermet::template!(Forms, "components/guide/chapters/forms.html");
pub struct Members;
hermet::template!(Members, "components/guide/chapters/members.html");
pub struct Static;
hermet::template!(Static, "components/guide/chapters/static.html");
pub struct Languages;
hermet::template!(Languages, "components/guide/chapters/languages.html");
pub struct Deploy;
hermet::template!(Deploy, "components/guide/chapters/deploy.html");
pub struct Trouble;
hermet::template!(Trouble, "components/guide/chapters/trouble.html");
pub struct Changes;
hermet::template!(Changes, "components/guide/chapters/changes.html");
pub struct More;
hermet::template!(More, "components/guide/chapters/more.html");
pub struct Words;
hermet::template!(Words, "components/guide/chapters/words.html");
