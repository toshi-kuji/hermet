//! The render program of this sample (`[package.metadata.hermet.prerender] native = "hermet-status"`).
//! `hermet build` runs it natively as `cargo run --locked -p hermet-status -- <temporary directory>`. It writes every page
//! the manifest declares with `.prerender()` or `.prerender_each(…)` there (the help pages), and `hermet build` checks them and moves them into
//! `.hermet/public`.

hermet::render_main!(hermet_status::manifest::app);
