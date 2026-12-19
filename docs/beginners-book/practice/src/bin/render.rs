//! The render program. `hermet build` runs it on the build machine: it renders each page that the manifest declares
//! with `.prerender()` and writes the HTML to a file. The last line is the whole program.

// The site, read from src/lib.rs as a module. (The Worker's library has no `rlib` to use here: see Cargo.toml.)
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::pages` and `crate::components` in the site's
// files mean the same here as in the Worker
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
