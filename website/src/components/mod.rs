//! The site's components. Each `.html` file holds a component's HTML, its CSS and, for a Client Island, its one
//! `<script type="module">`; Rust holds only the view types.
//!
//! - Client Islands with HTML: `theme_toggle`, `island_demo`, `terminal`, `code_check`, `start_commands`.
//! - Client Islands that are a script alone (their element is written where it is used): `stage` (`<x-stage>`: the
//!   clock every demo plays on, and its play button) and `headline` (`<x-headline>`: which headline shows).
//! - Client Islands that are a script alone, continued: `code_copy` (`<x-code>`: the Copy button of a code sample).
//! - Plain components: `font_preload` (in the `<head>` of every page), `site_header` (the header outside the book), `play_button`, and the guide's parts (`guide`).

use hermet::{Markup, Url};

pub mod guide;

/// The header outside the book: the logo, the theme switch and the links.
pub struct SiteHeader {
    logo_dark: Url,
    logo_light: Url,
    theme_toggle: Markup,
    search: Markup,
}
hermet::template!(SiteHeader, "components/site_header.html");

impl SiteHeader {
    pub fn markup() -> Markup {
        Self::with_search(Markup::empty())
    }

    pub fn with_search(search: Markup) -> Markup {
        Markup::of(&SiteHeader {
            search,
            logo_dark: hermet::static_url!("img/hermet-logo-dark.webp"),
            logo_light: hermet::static_url!("img/hermet-logo-light.webp"),
            theme_toggle: Markup::of(&ThemeToggle { label: "Switch theme" }),
        })
    }
}

/// Preloads Geist from the `<head>` of every page so the browser starts fetching it earlier, reducing layout shift
/// when the font replaces the fallback.
pub struct FontPreload {
    geist: Url,
}
hermet::template!(FontPreload, "components/font_preload.html");

impl FontPreload {
    pub fn markup() -> Markup {
        Markup::of(&FontPreload { geist: hermet::static_url!("fonts/geist-latin-wght-normal.woff2") })
    }
}

/// The one control of a demo: play, pause, resume. `<x-stage>` drives it.
pub struct PlayButton {
    pub demo: &'static str,
}
hermet::template!(PlayButton, "components/play_button.html");

/// The light and dark switch in the header.
pub struct ThemeToggle {
    pub label: &'static str,
}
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
