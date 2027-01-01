//! The render program of this sample: `hermet build` runs it natively, and it writes the pages the manifest declares with
//! `.prerender()`.

// The site, read from src/lib.rs as a module: the library is a cdylib alone, so that the Worker is built with LTO
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::…` in the site's files means the same here
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
