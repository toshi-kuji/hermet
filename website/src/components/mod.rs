//! The site's components. Each `.html` file holds a component's HTML, its CSS and, for a Client Island, its one
//! `<script type="module">`; Rust holds only the view types.
//!
//! - Client Islands with HTML: `theme_toggle`, `island_demo`, `terminal`, `code_check`, `start_commands`.
//! - Client Islands that are a script alone (their element is written where it is used): `stage` (`<x-stage>`: the
//!   clock every demo plays on, and its play button) and `headline` (`<x-headline>`: which headline shows).
//! - A plain component: `play_button`.

use hermet::Markup;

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
