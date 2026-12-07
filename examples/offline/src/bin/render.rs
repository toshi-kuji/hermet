//! The render program of this test site (`[package.metadata.hermet.prerender] native = "hermet-offline"`).
//! `hermet build` runs it natively; it writes every page the manifest declares with `.prerender()` or `.prerender_each(…)`.

hermet::render_main!(hermet_offline::manifest::app);
