//! The top page of each language (`/en`, `/ja`), generated at build time: the posts written in that language.

use hermet::{context, Markup, Result, Url};

use crate::{lang::Lang, posts};

pub struct Home {
    heading: &'static str,
    rows: Markup,
    hello: Url,
    hello_label: &'static str,
}
hermet::template!(Home, "pages/home.html");

pub struct Row {
    url: Url,
    title: &'static str,
}
hermet::template!(Row, "pages/home_row.html");

/// Called by the render program once for each language of the page, with that language
pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Home> {
    let lang = ctx.locale();
    let rows = posts::POSTS.iter().filter_map(|post| {
        posts::text(post.slug, lang).map(|(title, _)| Row {
            url: posts::url(post.slug, lang),
            title,
        })
    });
    let (heading, hello_label) = match lang {
        Lang::En => ("Posts", "Hello"),
        Lang::Ja => ("投稿", "こんにちは"),
    };
    let hello = lang.url(&Lang::path("/hello").expect("a path without a language"));
    Ok(Home {
        heading,
        rows: Markup::each(rows),
        hello,
        hello_label,
    })
}
