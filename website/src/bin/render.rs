//! The render program (`[package.metadata.hermet.prerender] native = "hermet-website"`).
//! `hermet build` runs it natively as `cargo run --locked -p hermet-website -- <temporary directory>`. It writes every page
//! the manifest declares with `.prerender(…)` there, and `hermet build` checks them and moves them into `.hermet/public`.

hermet::render_main!(hermet_website::manifest::app);
