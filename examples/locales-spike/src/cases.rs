//! What must not compile. Each case is behind a feature of its own, and `cases/run.sh` records what the compiler says
//! for each, with `cargo check` and with `cargo build`.
#![allow(dead_code, unused_imports)]

use hermet::{context, App, Markup, Page, Result};

use crate::{lang::Lang, pages::status::StatusView};

/// A second language type: the type of another site, named here by mistake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Other {
    #[locale(default)]
    De,
    Fr,
}

async fn load_other(_ctx: context::BundledPage<Other>) -> Result<StatusView> {
    Ok(StatusView { text: "other" })
}

async fn load_lang(_ctx: context::BundledPage<Lang>) -> Result<StatusView> {
    Ok(StatusView { text: "lang" })
}

// 1. A page whose load names another language type than the site's
#[cfg(feature = "page-other-type")]
pub fn page_other_type() -> App<Lang> {
    App::new(hermet::generated!()).locales::<Lang>().page(Page::at("/x", load_other).until_deploy())
}

// 2. A page whose load names a language type, on a site that declares none
#[cfg(feature = "page-lang-without-locales")]
pub fn page_lang_without_locales() -> App {
    App::new(hermet::generated!()).page(Page::at("/x", load_lang).until_deploy())
}

// 3. locale() on a context without a language
#[cfg(feature = "locale-on-plain")]
async fn locale_on_plain(ctx: context::BundledPage) -> Result<StatusView> {
    let _ = ctx.locale();
    Ok(StatusView { text: "plain" })
}

async fn part_other(_ctx: context::ServerIsland<Other>) -> Result<Markup> {
    Ok(Markup::of(&crate::pages::home::Fragment { text: "other".into() }))
}

async fn part_lang(ctx: context::ServerIsland<Lang>) -> Result<Markup> {
    Ok(Markup::of(&crate::pages::home::Fragment { text: ctx.locale().hello().into() }))
}

// 4. A Server Island that names another language type than its page's
#[cfg(feature = "island-other-type")]
pub mod island_other_type {
    use super::*;
    pub struct View;
    hermet::template!(View, "components/case_island.html", islands { "part": super::part_other });
    async fn load(_ctx: context::BundledPage<Lang>) -> Result<View> {
        Ok(View)
    }
    pub fn app() -> App<Lang> {
        App::new(hermet::generated!()).locales::<Lang>().page(Page::at("/x", load).until_deploy())
    }
}

// 5. A Server Island that names a language type, on a page whose load is written as today (no language)
#[cfg(feature = "island-lang-on-plain-page")]
pub mod island_lang_on_plain_page {
    use super::*;
    pub struct View;
    hermet::template!(View, "components/case_island.html", islands { "part": super::part_lang });
    async fn load() -> Result<View> {
        Ok(View)
    }
    pub fn app() -> App<Lang> {
        App::new(hermet::generated!()).locales::<Lang>().page(Page::at("/x", load).until_deploy())
    }
}

// 6. A Server Island that names a language type, on a site that declares none
#[cfg(feature = "island-lang-without-locales")]
pub mod island_lang_without_locales {
    use super::*;
    pub struct View;
    hermet::template!(View, "components/case_island.html", islands { "part": super::part_lang });
    async fn load(_ctx: context::BundledPage) -> Result<View> {
        Ok(View)
    }
    pub fn app() -> App {
        App::new(hermet::generated!()).page(Page::at("/x", load).until_deploy())
    }
}

// 7. An Island that takes the query, in an entry that declares none
#[cfg(feature = "island-query-undeclared")]
pub mod island_query_undeclared {
    use super::*;
    pub struct View;
    hermet::template!(View, "components/case_island.html", islands { "part": crate::pages::home::sorted });
}

// 8. A closure whose argument has no type written
#[cfg(feature = "closure-untyped")]
pub fn closure_untyped() -> App<Lang> {
    App::new(hermet::generated!()).locales::<Lang>().page(Page::at("/x", |ctx| async move { Ok(StatusView { text: ctx.locale().hello() }) }).until_deploy())
}

// 9. A path of one language type, given to another
#[cfg(feature = "path-other-type")]
fn path_other_type() -> Result<hermet::Url> {
    Ok(Lang::Ja.url(&Other::path("/articles/1")?))
}

/// Called by the manifest, so that each case that is turned on is part of the program: the check of a Server Island's
/// language type is made when the code of the page that has it is generated.
pub fn reach() {
    #[cfg(feature = "island-other-type")]
    let _ = island_other_type::app();
    #[cfg(feature = "island-lang-on-plain-page")]
    let _ = island_lang_on_plain_page::app();
    #[cfg(feature = "island-lang-without-locales")]
    let _ = island_lang_without_locales::app();
}
