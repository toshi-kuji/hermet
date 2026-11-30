//! The landing page (static generation). Everything on it is the same for every visitor, so the whole page is shared
//! HTML; what moves is done by Client Islands in the browser.
//! The Worker (the manifest) and the render program (`crate::prerender`) share the list of URLs and the view.

use hermet::{Markup, Url};
#[cfg(target_arch = "wasm32")]
use hermet::{Result, RouteParams};

use crate::components::{CodeCheck, IslandDemo, PlayButton, StartCommands, Terminal, ThemeToggle};

pub struct Home {
    logo_dark: Url,
    logo_light: Url,
    theme_toggle: Markup,
    island_demo: Markup,
    terminal: Markup,
    code_check: Markup,
    start_commands: Markup,
}
hermet::template!(Home, "pages/home.html");

/// The list of URLs to generate: passed to `Page::prerender` in the manifest, and rendered by the render program
pub fn paths() -> Vec<String> {
    vec!["/".to_string()]
}

pub fn view() -> Home {
    // Each demo has its own play button: the same component, rendered once per demo
    let play = || Markup::of(&PlayButton);
    Home {
        logo_dark: hermet::static_url!("img/hermet-logo-dark.png"),
        logo_light: hermet::static_url!("img/hermet-logo-light.png"),
        theme_toggle: Markup::of(&ThemeToggle),
        island_demo: Markup::of(&IslandDemo { play: play() }),
        terminal: Markup::of(&Terminal { play: play() }),
        code_check: Markup::of(&CodeCheck { play: play() }),
        start_commands: Markup::of(&StartCommands),
    }
}

/// The page's Load. `home.html` is a whole document and the page has no Server Island, so the manifest registers this
/// function as it is.
#[cfg(target_arch = "wasm32")]
pub async fn load(_params: RouteParams) -> Result<Option<Home>> {
    Ok(Some(view()))
}
