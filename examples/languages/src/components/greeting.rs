//! A Server Island: the Gate renders it for each request, in the language of the page it is on.

use hermet::{context, Result};

use crate::lang::Lang;

pub struct Greeting {
    text: &'static str,
}
hermet::template!(Greeting, "components/greeting.html");

pub async fn render(ctx: context::ServerIsland<Lang>) -> Result<Greeting> {
    let text = match ctx.locale() {
        Lang::En => "Welcome, visitor.",
        Lang::Ja => "ようこそ。",
    };
    Ok(Greeting { text })
}
