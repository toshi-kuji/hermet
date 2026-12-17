use hermet::{context, Result, Url};

use crate::lang::Lang;

pub struct ArticleView {
    lang: &'static str,
    dir: &'static str,
    hello: &'static str,
    id: String,
    japanese: Url,
}
hermet::template!(ArticleView, "pages/article.html");

pub async fn load(ctx: context::Page<Lang>) -> Result<Option<ArticleView>> {
    let lang = ctx.locale();
    let id = ctx.params().require("id")?.to_string();
    let _shared = ctx.shared();
    Ok(Some(ArticleView { lang: lang.tag(), dir: lang.dir().as_str(), hello: lang.hello(), id, japanese: ctx.url_in(Lang::Ja) }))
}
