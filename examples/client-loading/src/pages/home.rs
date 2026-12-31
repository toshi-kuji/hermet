//! The page without a chart, with the Client Islands whose JS is not loaded with the page: on hover, when a media
//! query matches, and when the element comes on screen (it is far down the page).

use hermet::{Markup, Result};

use crate::components::{NarrowView, RevealView, SeenView};

pub struct Home {
    title: &'static str,
    reveal: Markup,
    narrow: Markup,
    seen: Markup,
}
hermet::template!(Home, "pages/home.html");

pub async fn load() -> Result<Option<Home>> {
    let reveal = Markup::of(&RevealView {
        label: "Show the note",
        text: "This text was shown by JS that loaded when the button was first reached.",
    });
    let narrow = Markup::of(&NarrowView {
        text: "The JS of this element loads on a narrow screen.",
    });
    let seen = Markup::of(&SeenView {
        text: "The JS of this element loads when it comes on screen.",
    });
    Ok(Some(Home {
        title: "Client loading checks",
        reveal,
        narrow,
        seen,
    }))
}
