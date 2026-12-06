//! The App manifest. No page is registered here: the package in render/ writes them at build time, and Static Assets
//! answers them before the Gate runs. A URL that was not generated reaches the Gate, matches no route, and gets 404.

use hermet::App;

pub fn app() -> App {
    App::new(hermet::generated!())
}
