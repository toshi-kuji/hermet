use hermet::{context, Result, Url};

use crate::lang::Lang;

pub struct AboutView {
    lang: &'static str,
    dir: &'static str,
    hello: &'static str,
    here: String,
    home: Url,
}
hermet::template!(AboutView, "pages/about.html");

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<AboutView> {
    let lang = ctx.locale();
    Ok(AboutView { lang: lang.tag(), dir: lang.dir().as_str(), hello: lang.hello(), here: ctx.url().as_str().to_string(), home: lang.url(&Lang::path("/")?) })
}
