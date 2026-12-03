//! The page without a chart, with a Client Island whose JS loads on hover.

use hermet::{Markup, Result, RouteParams};

use crate::components::RevealView;

pub struct Home {
    title: &'static str,
    reveal: Markup,
}
hermet::template!(Home, "pages/home.html");

pub async fn load(_params: RouteParams) -> Result<Option<Home>> {
    let reveal = Markup::of(&RevealView { label: "Show the note", text: "This text was shown by JS that loaded when the button was first reached." });
    Ok(Some(Home { title: "Client loading checks", reveal }))
}
