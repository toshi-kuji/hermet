//! The site's components. Each `.html` file holds a component's HTML, its CSS and, for a Client Island, its one
//! `<script type="module">`; Rust holds only the view types.
//!
//! - Client Islands with HTML: `theme_toggle`, `island_demo`, `terminal`, `code_check`, `start_commands`.
//! - Client Islands that are a script alone (their element is written where it is used): `stage` (`<x-stage>`: the
//!   clock every demo plays on, and its play button) and `headline` (`<x-headline>`: which headline shows).
//! - Client Islands that are a script alone, continued: `code_copy` (`<x-code>`: the Copy button of a code sample).
//! - Plain components: `font_preload` (in the `<head>` of every page), `site_header` (the header outside the book), `language_link` (in it), `play_button`, and the guide's parts (`guide`).

use hermet::{Markup, Url};

use crate::manifest::Lang;

pub mod guide;

/// The header outside the book: the logo, the theme switch, the other language and the links.
pub struct SiteHeader {
    logo_dark: Url,
    logo_light: Url,
    theme_toggle: Markup,
    search: Markup,
    language: Markup,
    home_url: Url,
    skip: &'static str,
    nav_label: &'static str,
    guide: String,
    guide_url: Url,
    book: String,
    book_url: Url,
    faq: String,
    faq_url: Url,
    docs: &'static str,
}
hermet::template!(SiteHeader, "components/site_header.html");

impl SiteHeader {
    /// `path` is the page's path without a language.
    pub fn markup(lang: Lang, path: &str) -> Markup {
        Self::with_search(lang, lang.other(path), Markup::empty())
    }

    /// `other` is the URL of the same page in the other language, if it is written in it.
    pub fn with_search(lang: Lang, other: Option<Url>, search: Markup) -> Markup {
        let language = lang.pick(("ja", "日本語"), ("en", "English"));
        let (guide, book, faq) = (lang.link("/guide"), lang.link("/book/"), lang.link("/faq"));
        Markup::of(&SiteHeader {
            search,
            language: Markup::each(other.map(|href| LanguageLink { href, code: language.0, name: language.1 })),
            logo_dark: hermet::static_url!("img/hermet-logo-dark.webp"),
            logo_light: hermet::static_url!("img/hermet-logo-light.webp"),
            theme_toggle: Markup::of(&ThemeToggle { label: lang.pick("Switch theme", "テーマを切り替える") }),
            home_url: lang.link("/").href,
            skip: lang.pick("Skip to main content", "本文へスキップ"),
            nav_label: lang.pick("Site", "サイト"),
            guide: guide.label(lang.pick("Guide", "ガイド")),
            guide_url: guide.href,
            book: book.label(lang.pick("Book", "入門書")),
            book_url: book.href,
            faq: faq.label("Q&A"),
            faq_url: faq.href,
            // The README on GitHub is in English
            docs: lang.pick("Docs", "Docs（英語）"),
        })
    }
}

/// The page being read, in the other language.
struct LanguageLink {
    href: Url,
    code: &'static str,
    name: &'static str,
}
hermet::template!(LanguageLink, "components/language_link.html");

/// Preloads Geist from the `<head>` of every page so the browser starts fetching it earlier, reducing layout shift
/// when the font replaces the fallback.
pub struct FontPreload {
    geist: Url,
}
hermet::template!(FontPreload, "components/font_preload.html");

impl FontPreload {
    pub fn markup() -> Markup {
        Markup::of(&FontPreload { geist: hermet::static_url!("fonts/geist-latin-wght-normal.woff2") })
    }
}

/// The one control of a demo: play, pause, resume. `<x-stage>` drives it.
pub struct PlayButton {
    demo: &'static str,
    play: String,
}
hermet::template!(PlayButton, "components/play_button.html");

impl PlayButton {
    /// `demo` names the demo in `lang`. `stage.html` writes the label again with the same words when the state changes.
    pub fn new(lang: Lang, demo: &'static str) -> Self {
        Self { demo, play: lang.pick(format!("Play {demo}"), format!("{demo}を再生")) }
    }
}

/// The light and dark switch in the header.
pub struct ThemeToggle {
    pub label: &'static str,
}
hermet::template!(ThemeToggle, "components/theme_toggle.html");

/// 01: a page whose Server Islands arrive after the shared HTML (a reproduction in the browser).
pub struct IslandDemo {
    play: Markup,
    view_as: &'static str,
    guest: &'static str,
    member: &'static str,
    shared: &'static str,
    hello: &'static str,
    cart: &'static str,
    cart_items: &'static str,
    timeline: &'static str,
    row_header: &'static str,
    row_cart: &'static str,
}
hermet::template!(IslandDemo, "components/island_demo.html");

impl IslandDemo {
    pub fn new(lang: Lang, play: Markup) -> Self {
        Self {
            play,
            view_as: lang.pick("View as", "表示する相手"),
            guest: lang.pick("Guest", "ゲスト"),
            member: lang.pick("Member", "会員"),
            shared: lang.pick("Shared HTML", "共有HTML"),
            hello: lang.pick("Hi, mika", "mikaさん、こんにちは"),
            cart: lang.pick("mika's cart", "mikaさんのカート"),
            cart_items: lang.pick("In your cart: 2 items", "カートの中: 2点"),
            timeline: lang.pick("When each part of the response arrived", "レスポンスの各部分が届いた時間"),
            row_header: lang.pick("Island: header", "Island: ヘッダー"),
            row_cart: lang.pick("Island: cart", "Island: カート"),
        }
    }
}

/// 02: a terminal that types the commands from a new site to a deploy.
pub struct Terminal {
    play: Markup,
    label: &'static str,
}
hermet::template!(Terminal, "components/terminal.html");

impl Terminal {
    pub fn new(lang: Lang, play: Markup) -> Self {
        Self {
            play,
            label: lang.pick("Terminal: hermet new, hermet check, hermet dev, hermet build and hermet deploy --no-build, each succeeding.", "ターミナル: hermet new、hermet check、hermet dev、hermet build、hermet deploy --no-buildが、それぞれ成功している様子。"),
        }
    }
}

/// 03: code that is written, checked, and written again.
pub struct CodeCheck {
    play: Markup,
    error: &'static str,
    success: &'static str,
}
hermet::template!(CodeCheck, "components/code_check.html");

impl CodeCheck {
    pub fn new(lang: Lang, play: Markup) -> Self {
        Self {
            play,
            error: lang.pick("Error", "エラー"),
            success: lang.pick("Success", "成功"),
        }
    }
}

/// The commands to start with, and a copy button.
pub struct StartCommands {
    copy: &'static str,
}
hermet::template!(StartCommands, "components/start_commands.html");

impl StartCommands {
    pub fn new(lang: Lang) -> Self {
        Self {
            copy: lang.pick("Copy", "コピー"),
        }
    }
}
