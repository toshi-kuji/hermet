//! The landing page (static generation). Everything on it is the same for every visitor, so the whole page is shared
//! HTML; what moves is done by Client Islands in the browser.

use hermet::{context, Markup, Result};

use crate::components::{CodeCheck, FontPreload, IslandDemo, PlayButton, SiteHeader, StartCommands, Terminal};
use crate::manifest::Lang;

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
pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Home>> {
    // Each demo has its own play button: the same component, rendered once per demo with its label
    let lang = ctx.locale();
    let play = |en, ja| Markup::of(&PlayButton::new(lang, lang.pick(en, ja)));
    Ok(Some(Home {
        font_preload: FontPreload::markup(),
        header: SiteHeader::markup(lang, "/"),
        island_demo: Markup::of(&IslandDemo::new(lang, play("Server Islands demo", "Server Islandsのデモ"))),
        terminal: Markup::of(&Terminal::new(lang, play("CLI workflow demo", "CLI操作のデモ"))),
        code_check: Markup::of(&CodeCheck::new(lang, play("Compiler check demo", "コンパイラによるチェックのデモ"))),
        start_commands: Markup::of(&StartCommands::new(lang)),
    }))
}
