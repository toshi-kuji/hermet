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

// 5. A Server Island that names another language type than the site's, on a page whose load takes no language: the
//    page has the site's language type, and the Island is compared with it
#[cfg(feature = "island-other-on-plain-load")]
pub mod island_other_on_plain_load {
    use super::*;
    pub struct View;
    hermet::template!(View, "components/case_island.html", islands { "part": super::part_other });
    async fn load() -> Result<View> {
        Ok(View)
    }
    pub fn app() -> App<Lang> {
        App::new(hermet::generated!()).locales().page(Page::at("/x", load).until_deploy())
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

// 10. A Server Island that takes the language, on a page the manifest keeps out of the languages
#[cfg(feature = "island-lang-on-unlocalized")]
pub mod island_lang_on_unlocalized {
    use super::*;
    pub struct View;
    hermet::template!(View, "components/case_island.html", islands { "part": super::part_lang });
    async fn load() -> Result<View> {
        Ok(View)
    }
    pub fn app() -> App<Lang> {
        App::new(hermet::generated!()).locales().page(Page::at("/x", load).until_deploy().unlocalized())
    }
}

// 11. .unlocalized() on a page whose load takes the language
#[cfg(feature = "unlocalized-on-lang-load")]
pub fn unlocalized_on_lang_load() -> App<Lang> {
    App::new(hermet::generated!()).locales().page(Page::at("/x", load_lang).until_deploy().unlocalized())
}

// 12. A page held in a variable whose type is written `Page` (a page of a site without languages), given to a site
//     with languages
#[cfg(feature = "page-typed-without-language")]
pub fn page_typed_without_language() -> App<Lang> {
    let page: Page = Page::at("/x", crate::pages::status::load).until_deploy();
    App::new(hermet::generated!()).locales().page(page)
}

// 13. A Server Island of another language type, in the layout of a page whose load takes no language
#[cfg(feature = "island-other-in-layout")]
pub mod island_other_in_layout {
    use super::*;
    use hermet::{PageMain, PageMarkup, Template};
    pub struct Frame {
        main: PageMarkup,
    }
    hermet::template!(Frame, "components/frame.html", islands { "frame_greeting": super::part_other });
    fn frame<V: Template>(main: PageMain<V>) -> Frame {
        Frame { main: main.into_markup() }
    }
    pub fn app() -> App<Lang> {
        App::new(hermet::generated!()).locales().page(Page::at("/x", crate::pages::status::fragment).layout(frame).until_deploy())
    }
}

// 14. A Server Island with the site's language, in a layout given through a PageBody (the form before Page::at took a
//     load as it is): the PageBody wires its Islands before the page meets the manifest
#[cfg(feature = "island-lang-in-pagebody-layout")]
pub mod island_lang_in_pagebody_layout {
    use super::*;
    use hermet::{PageBody, RouteParams};
    async fn load(_params: RouteParams) -> Result<Option<crate::pages::status::FragmentView>> {
        Ok(None)
    }
    pub fn app() -> App<Lang> {
        App::new(hermet::generated!()).locales().page(Page::at("/x", PageBody::bundled(load).layout(crate::pages::status::frame)).until_deploy())
    }
}

// 15. .locales() where nothing names the language type
#[cfg(feature = "locales-without-a-type")]
pub fn locales_without_a_type() {
    let _ = App::new(hermet::generated!()).locales().page(Page::at("/x", crate::pages::status::load).until_deploy());
}

// 16. .locales() with the type taken from the return type, and a page of another language type
#[cfg(feature = "locales-inferred-other-page")]
pub fn locales_inferred_other_page() -> App<Lang> {
    App::new(hermet::generated!()).locales().page(Page::at("/x", load_other).until_deploy())
}

// 17. A page whose load takes no language, made and never given to a manifest: nothing says which site it is for
#[cfg(feature = "page-without-a-manifest")]
pub fn page_without_a_manifest() {
    let _page = Page::at("/x", crate::pages::status::load).until_deploy();
}

/// Called by the manifest, so that each case that is turned on is part of the program: the check of a Server Island's
/// language type is made when the code of the page that has it is generated.
pub fn reach() {
    #[cfg(feature = "island-other-type")]
    let _ = island_other_type::app();
    #[cfg(feature = "island-other-on-plain-load")]
    let _ = island_other_on_plain_load::app();
    #[cfg(feature = "island-lang-on-unlocalized")]
    let _ = island_lang_on_unlocalized::app();
    #[cfg(feature = "island-other-in-layout")]
    let _ = island_other_in_layout::app();
    #[cfg(feature = "island-lang-in-pagebody-layout")]
    let _ = island_lang_in_pagebody_layout::app();
    #[cfg(feature = "island-lang-without-locales")]
    let _ = island_lang_without_locales::app();
}
