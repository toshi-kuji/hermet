//! The manifest: the language type is named once, and a page is written once.

use hermet::{context, App, Cache, Member, Page};

use crate::{lang::Lang, pages};

pub const MEMBER: Member = Member::new("member");

pub fn app() -> App<Lang> {
    crate::cases::reach();
    App::new(hermet::generated!())
        // The language type is the one in this function's return type: it is not written again
        .locales()
        // context::BundledPage<Lang>, with two Server Islands that take the language
        .page(Page::at("/", pages::home::load).until_deploy())
        // context::Page<Lang>: reads Shared
        .page(Page::at("/articles/{id}", pages::article::load).cache(Cache::Ttl(60)))
        // context::BundledPage<Lang>, generated at build time: about.html, ja/about.html, pt-br/about.html, ar/about.html
        .page(Page::at("/about", pages::about::load).prerender())
        // context::MemberPage<Lang>, with only_for
        .page(Page::at("/account", pages::account::load).only_for([MEMBER]).cache(Cache::None))
        // A load of today (no context, no language), opted out: one page, at /status only
        .page(Page::at("/status", pages::status::load).until_deploy().unlocalized())
        // The same load without the opt-out: /terms, /ja/terms, /pt-br/terms, /ar/terms
        .page(Page::at("/terms", pages::status::load).until_deploy())
        // A context without a language: one page per language too, here generated at build time
        .page(Page::at("/plain", pages::status::plain).prerender())
        // A load without a language, with a Server Island that takes the language
        .page(Page::at("/notice", pages::status::notice).until_deploy())
        // A load without a language, in a layout that has a Server Island with the language
        .page(Page::at("/framed", pages::status::fragment).layout(pages::status::frame).until_deploy())
        // A closure: the type of its argument is written
        .page(Page::at("/hello", |ctx: context::BundledPage<Lang>| async move { Ok(pages::status::StatusView { text: ctx.locale().hello() }) }).until_deploy())
}
