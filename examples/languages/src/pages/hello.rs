//! A page rendered on request (`/en/hello`, `/ja/hello`), cached per language, with a Server Island that reads the
//! language of the page it is on.

use hermet::{context, Result};

use crate::lang::Lang;

pub struct Hello {
    heading: &'static str,
    copy_before: &'static str,
    here: String,
    copy_after: &'static str,
}
hermet::template!(Hello, "pages/hello.html", islands { "greeting": crate::components::greeting::render });

pub async fn load(ctx: context::Page<Lang>) -> Result<Hello> {
    let (heading, copy_before, copy_after) = match ctx.locale() {
        Lang::En => ("Hello", "This copy is at ", "."),
        Lang::Ja => ("こんにちは", "このページは ", " にあります。"),
    };
    Ok(Hello {
        heading,
        copy_before,
        here: ctx.url().as_str().to_string(),
        copy_after,
    })
}
