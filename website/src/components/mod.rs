//! The site's components. Each `.html` file holds a component's HTML, its CSS and, for a Client Island, its one
//! `<script type="module">`; Rust holds only the view types.
//!
//! - Client Islands with HTML: `theme_toggle`, `island_demo`, `terminal`, `code_check`, `start_commands`.
//! - Client Islands that are a script alone (their element is written where it is used): `stage` (`<x-stage>`: the
//!   clock every demo plays on, and its play button) and `headline` (`<x-headline>`: which headline shows).
//! - Client Islands that are a script alone, continued: `code_copy` (`<x-code>`: the Copy button of a code sample).
//! - Plain components: `font_preload` (in the `<head>` of every page), `site_header` (the header outside the book), `language_link` (in it), `play_button`, the guide's parts (`guide`), and the
//!   running text of a page (`text`).

use hermet::{Markup, Url};

use crate::manifest::Lang;

pub mod guide;
pub mod text;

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
    guide: &'static str,
    guide_url: Url,
    book: &'static str,
    book_url: Url,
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
        Markup::of(&SiteHeader {
            search,
            language: Markup::each(other.map(|href| LanguageLink {
                href,
                code: language.0,
                name: language.1,
            })),
            logo_dark: hermet::static_url!("img/hermet-logo-dark.webp"),
            logo_light: hermet::static_url!("img/hermet-logo-light.webp"),
            theme_toggle: ThemeToggle::markup(lang),
            home_url: lang.link("/"),
            skip: lang.pick("Skip to main content", "本文へスキップ"),
            nav_label: lang.pick("Site", "サイトメニュー"),
            guide: lang.pick("Guide", "ガイド"),
            guide_url: lang.link("/guide"),
            book: lang.pick("Book", "入門書"),
            book_url: lang.link("/book/"),
            faq_url: lang.link("/faq"),
            docs: lang.docs(),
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
        Markup::of(&FontPreload {
            geist: hermet::static_url!("fonts/geist-latin-wght-normal.woff2"),
        })
    }
}

/// The one control of a demo: play, pause, resume. `<x-stage>` drives it.
pub struct PlayButton {
    play: String,
    pause: String,
    resume: String,
    again: String,
}
hermet::template!(PlayButton, "components/play_button.html");

impl PlayButton {
    /// `demo` names the demo in `lang`. `stage.html` changes the label with the state.
    pub fn new(lang: Lang, demo: &'static str) -> Self {
        Self {
            play: lang.pick(format!("Play {demo}"), format!("{demo}を再生")),
            pause: lang.pick(format!("Pause {demo}"), format!("{demo}を一時停止")),
            resume: lang.pick(format!("Resume {demo}"), format!("{demo}を再開")),
            again: lang.pick(
                format!("Play {demo} again"),
                format!("{demo}をもう一度再生"),
            ),
        }
    }
}

/// The light and dark switch in the header.
pub struct ThemeToggle {
    label: &'static str,
    light: &'static str,
    dark: &'static str,
}
hermet::template!(ThemeToggle, "components/theme_toggle.html");

impl ThemeToggle {
    /// `label` is the name of the button before the script runs. The script names the theme it switches to.
    pub fn markup(lang: Lang) -> Markup {
        Markup::of(&ThemeToggle {
            label: lang.pick("Switch theme", "テーマを切り替える"),
            light: lang.pick("Switch to light theme", "ライトテーマに切り替える"),
            dark: lang.pick("Switch to dark theme", "ダークテーマに切り替える"),
        })
    }
}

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
    product: &'static str,
    product_text: &'static str,
    note_before: &'static str,
    note_link: &'static str,
    note_after: &'static str,
    timeline: &'static str,
    row_header: &'static str,
    row_cart: &'static str,
    // What the script writes: a value goes where its name is in braces
    hello_name: &'static str,
    cart_name: &'static str,
    guest_cart: &'static str,
    items: &'static str,
    login: &'static str,
    waiting: &'static str,
    loading: &'static str,
    start: &'static str,
    done: &'static str,
}
hermet::template!(IslandDemo, "components/island_demo.html");

/// The sentence under the demo, around its link to the shop sample. The page gives it, in its language.
pub struct IslandNote {
    pub before: &'static str,
    pub link: &'static str,
    pub after: &'static str,
}

impl IslandDemo {
    pub fn new(lang: Lang, play: Markup, note: IslandNote) -> Self {
        Self {
            note_before: note.before,
            note_link: note.link,
            note_after: note.after,
            product: lang.pick("Ethiopia, light roast", "エチオピア 浅煎り"),
            product_text: lang.pick(
                "This month's roast. The same HTML for everyone.",
                "今月のコーヒー豆です。このHTMLは全員に共通です。",
            ),
            play,
            view_as: lang.pick("View as", "表示を切り替え"),
            guest: lang.pick("Guest", "ゲスト"),
            member: lang.pick("Member", "会員"),
            shared: lang.pick("Shared HTML", "共有HTML"),
            hello: lang.pick("Hi, mika", "mikaさん、こんにちは"),
            cart: lang.pick("mika's cart", "mikaさんのカート"),
            cart_items: lang.pick("In your cart: 2 items", "商品2点"),
            timeline: lang.pick(
                "When each part of the response arrived",
                "レスポンスの各部分が届くまでの時間",
            ),
            row_header: lang.pick("Island: header", "Island: ヘッダー"),
            row_cart: lang.pick("Island: cart", "Island: カート"),
            hello_name: lang.pick("Hi, {name}", "{name}さん、こんにちは"),
            cart_name: lang.pick("{name}'s cart", "{name}さんのカート"),
            guest_cart: lang.pick("Guest cart", "ゲストのカート"),
            items: lang.pick("In your cart: {n} items", "商品{n}点"),
            login: lang.pick("Log in", "ログイン"),
            waiting: lang.pick("waiting", "待機中"),
            loading: lang.pick("Loading…", "読み込み中…"),
            start: lang.pick(
                "Loading Server Islands for {who}.",
                "Server Islandsを読み込んでいます（{who}として表示）。",
            ),
            done: lang.pick(
                "{who} loaded: {header}, {cart} ({n} items).",
                "読み込みが完了しました（{who}として表示）: {header}、{cart}（{n}点）。",
            ),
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
            label: lang.pick("Terminal: hermet new, hermet check, hermet dev, hermet build and hermet deploy --no-build, each succeeding.", "ターミナル: hermet new、hermet check、hermet dev、hermet build、hermet deploy --no-buildを順に実行し、すべて成功した画面。"),
        }
    }
}

/// 03: code that is written, checked, and written again.
pub struct CodeCheck {
    play: Markup,
    human: &'static str,
    designs: &'static str,
    implements: &'static str,
    compiler: &'static str,
    checks: &'static str,
    error: &'static str,
    success: &'static str,
    comment: &'static str,
}
hermet::template!(CodeCheck, "components/code_check.html");

impl CodeCheck {
    pub fn new(lang: Lang, play: Markup) -> Self {
        Self {
            play,
            human: lang.pick("Human", "人間"),
            designs: lang.pick("designs.", "設計する"),
            implements: lang.pick("implements.", "実装する"),
            compiler: lang.pick("Compiler & CI", "コンパイラとCI"),
            checks: lang.pick("check.", "チェックする"),
            error: lang.pick("Error", "エラー"),
            success: lang.pick("Success", "成功"),
            comment: lang.pick(
                "// Every page must choose how long it stays in Workers Cache",
                "// どのページも、Workers Cacheに残す長さを必ず選ぶ",
            ),
        }
    }
}

/// The commands to start with, and a copy button.
pub struct StartCommands {
    commands: &'static str,
    copy: &'static str,
    copied: &'static str,
    selected: &'static str,
}
hermet::template!(StartCommands, "components/start_commands.html");

impl StartCommands {
    pub fn new(lang: Lang) -> Self {
        Self {
            commands: lang.pick("Getting started commands", "最初に実行するコマンド"),
            copy: lang.pick("Copy", "コピー"),
            copied: lang.pick("Copied", "コピーしました"),
            selected: lang.pick("Selected", "選択しました"),
        }
    }
}
