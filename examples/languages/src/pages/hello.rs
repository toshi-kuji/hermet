//! A page rendered on request (`/en/hello`, `/ja/hello`), cached per language, with a Server Island that reads the
//! language of the page it is on.

use hermet::{context, Result};

use crate::lang::Lang;

pub struct Hello {
    heading: &'static str,
    here: String,
}
hermet::template!(Hello, "pages/hello.html", islands { "greeting": crate::components::greeting::render });

pub async fn load(ctx: context::Page<Lang>) -> Result<Hello> {
    let heading = match ctx.locale() {
        Lang::En => "Hello",
        Lang::Ja => "こんにちは",
    };
    Ok(Hello { heading, here: ctx.url().as_str().to_string() })
}
