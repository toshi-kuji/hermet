//! The home page: its `load` takes the language with the context, and so do its two Server Islands.

use hermet::{context, Markup, Result, Url};

use crate::lang::Lang;

pub struct HomeView {
    lang: &'static str,
    dir: &'static str,
    hello: &'static str,
    about: Url,
    languages: Markup,
}
hermet::template!(HomeView, "pages/home.html", islands {
    "greeting": crate::pages::home::greeting,
    "sorted": crate::pages::home::sorted with query("sort"),
});

struct LanguageLink {
    href: Url,
    tag: &'static str,
}
hermet::template!(LanguageLink, "pages/home/language.html");

pub struct Fragment {
    pub text: String,
}
hermet::template!(Fragment, "pages/home/fragment.html");

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<HomeView> {
    let lang = ctx.locale();
    // A link to another page, in this page's language: the existing template mechanism, with a URL made from the type
    let about = lang.url(&Lang::path("/about")?);
    // The same page in every language of the site. That a URL can be made does not say the page exists there
    let links: Vec<LanguageLink> = Lang::ALL.iter().map(|l| LanguageLink { href: ctx.url_in(*l), tag: l.tag() }).collect();
    Ok(HomeView { lang: lang.tag(), dir: lang.dir().as_str(), hello: lang.hello(), about, languages: Markup::each(&links) })
}

/// A Server Island: it has the language of the page it is on.
pub async fn greeting(ctx: context::ServerIsland<Lang>) -> Result<Markup> {
    let who = if ctx.session().is_some() { "member" } else { "guest" };
    Ok(Markup::of(&Fragment { text: format!("{}, {who}", ctx.locale().hello()) }))
}

/// A Server Island that reads the page's query, with the language.
pub async fn sorted(ctx: context::ServerIsland<context::WithQuery<Lang>>) -> Result<Option<Markup>> {
    let Some(sort) = ctx.query().get("sort") else { return Ok(None) };
    Ok(Some(Markup::of(&Fragment { text: format!("{}: {sort}", ctx.locale().tag()) })))
}
