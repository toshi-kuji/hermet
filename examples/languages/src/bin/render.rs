//! The render program of this sample (`[package.metadata.hermet.prerender] native = "hermet-languages"`). `hermet build`
//! runs it natively; it writes every page the manifest generates at build time, in each of its languages.

// The site, read from src/lib.rs as a module: the library is a cdylib alone, so that the Worker is built with LTO
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
