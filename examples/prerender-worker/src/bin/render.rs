//! The render program of this sample (`[package.metadata.hermet.prerender] native = "hermet-prerender-worker"`).
//! `hermet build` runs it natively as `cargo run --locked -p hermet-prerender-worker -- <temporary directory>`. It writes
//! every page the manifest declares with `.prerender()` or `.prerender_each(…)` there, and `hermet build` checks them and moves them into
//! `.hermet/public`.

hermet::render_main!(hermet_prerender_worker::manifest::app);
