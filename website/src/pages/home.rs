//! The landing page (static generation). Everything on it is the same for every visitor, so the whole page is shared
//! HTML; what moves is done by Client Islands in the browser.

use hermet::{Markup, Result, RouteParams};

use crate::components::{CodeCheck, FontPreload, IslandDemo, PlayButton, SiteHeader, StartCommands, Terminal};

pub struct Home {
    font_preload: Markup,
    header: Markup,
    island_demo: Markup,
    terminal: Markup,
    code_check: Markup,
    start_commands: Markup,
}
hermet::template!(Home, "pages/home.html");

/// The page's Load. `home.html` is a whole document and the page has no Server Island, so the manifest registers this
/// function as it is. At build time the render program calls it once, for `/` (`.prerender()` in the manifest); it
/// takes no `Shared`, so it uses only what is deployed with the code.
pub async fn load(_params: RouteParams) -> Result<Option<Home>> {
    // Each demo has its own play button: the same component, rendered once per demo with its label
    let play = |demo| Markup::of(&PlayButton { demo });
    Ok(Some(Home {
        font_preload: FontPreload::markup(),
        header: SiteHeader::markup(),
        island_demo: Markup::of(&IslandDemo { play: play("Server Islands demo") }),
        terminal: Markup::of(&Terminal { play: play("CLI workflow demo") }),
        code_check: Markup::of(&CodeCheck { play: play("Compiler check demo") }),
        start_commands: Markup::of(&StartCommands),
    }))
}
