//! The manifest: the language type is named once, and a page is written once.

use hermet::{context, App, Cache, Member, Page};

use crate::{lang::Lang, pages};

pub const MEMBER: Member = Member::new("member");

pub fn app() -> App<Lang> {
    crate::cases::reach();
    App::new(hermet::generated!())
        .locales::<Lang>()
        // context::BundledPage<Lang>, with two Server Islands that take the language
        .page(Page::at("/", pages::home::load).until_deploy())
        // context::Page<Lang>: reads Shared
        .page(Page::at("/articles/{id}", pages::article::load).cache(Cache::Ttl(60)))
        // context::BundledPage<Lang>, generated at build time: about.html, ja/about.html, pt-br/about.html, ar/about.html
        .page(Page::at("/about", pages::about::load).prerender())
        // context::MemberPage<Lang>, with only_for
        .page(Page::at("/account", pages::account::load).only_for([MEMBER]).cache(Cache::None))
        // A load of today (no context, no language): one page, at its path as written
        .page(Page::at("/status", pages::status::load).until_deploy())
        // A context without a language on a site with languages: one page too
        .page(Page::at("/plain", pages::status::plain).until_deploy())
        // A closure: the type of its argument is written
        .page(Page::at("/hello", |ctx: context::BundledPage<Lang>| async move { Ok(pages::status::StatusView { text: ctx.locale().hello() }) }).until_deploy())
}
