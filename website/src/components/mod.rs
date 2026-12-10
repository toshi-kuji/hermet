//! The site's components. Each `.html` file holds a component's HTML, its CSS and, for a Client Island, its one
//! `<script type="module">`; Rust holds only the view types.
//!
//! - Client Islands with HTML: `theme_toggle`, `island_demo`, `terminal`, `code_check`, `start_commands`.
//! - Client Islands that are a script alone (their element is written where it is used): `stage` (`<x-stage>`: the
//!   clock every demo plays on, and its play button) and `headline` (`<x-headline>`: which headline shows).
//! - Client Islands that are a script alone, continued: `code_copy` (`<x-code>`: the Copy button of a code sample).
//! - Plain components: `site_header` (the header of every page), `play_button`, and the guide's parts (`guide`).

use hermet::{Markup, Url};

pub mod guide;

/// The header of every page: the logo, the theme switch and the links.
pub struct SiteHeader {
    logo_dark_1x: Url,
    logo_dark_2x: Url,
    logo_dark_3x: Url,
    logo_light_1x: Url,
    logo_light_2x: Url,
    logo_light_3x: Url,
    theme_toggle: Markup,
}
hermet::template!(SiteHeader, "components/site_header.html");

impl SiteHeader {
    pub fn markup() -> Markup {
        Markup::of(&SiteHeader {
            logo_dark_1x: hermet::static_url!("img/hermet-logo-dark-1x.webp"),
            logo_dark_2x: hermet::static_url!("img/hermet-logo-dark-2x.webp"),
            logo_dark_3x: hermet::static_url!("img/hermet-logo-dark-3x.webp"),
            logo_light_1x: hermet::static_url!("img/hermet-logo-light-1x.webp"),
            logo_light_2x: hermet::static_url!("img/hermet-logo-light-2x.webp"),
            logo_light_3x: hermet::static_url!("img/hermet-logo-light-3x.webp"),
            theme_toggle: Markup::of(&ThemeToggle),
        })
    }
}

/// The one control of a demo: play, pause, resume. `<x-stage>` drives it.
pub struct PlayButton;
hermet::template!(PlayButton, "components/play_button.html");

/// The light and dark switch in the header.
pub struct ThemeToggle;
hermet::template!(ThemeToggle, "components/theme_toggle.html");

/// 01: a page whose Server Islands arrive after the shared HTML (a reproduction in the browser).
pub struct IslandDemo {
    pub play: Markup,
}
hermet::template!(IslandDemo, "components/island_demo.html");

/// 02: a terminal that types the commands from a new site to a deploy.
pub struct Terminal {
    pub play: Markup,
}
hermet::template!(Terminal, "components/terminal.html");

/// 03: code that is written, checked, and written again.
pub struct CodeCheck {
    pub play: Markup,
}
hermet::template!(CodeCheck, "components/code_check.html");

/// The commands to start with, and a copy button.
pub struct StartCommands;
hermet::template!(StartCommands, "components/start_commands.html");
