//! The App manifest (plan 5.4).

use hermet::App;

pub fn app() -> App {
    // The guide pages are not registered here. A separate package (render/) renders them natively at build time and they are
    // served from Static Assets (plan 5.8, 6.1). In production, Static Assets returns the finished HTML before the Gate runs. A URL
    // that was not generated reaches the Gate, matches no route, and gets 404. The rendering code (templates, page list) is not in this Wasm
    App::new(hermet::generated!())
}
