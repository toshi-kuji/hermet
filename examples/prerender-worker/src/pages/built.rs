//! A page whose `load` calls something the Worker's Wasm does not have: `hermet::built_html`, which checks HTML made at
//! build time. The function is written once, with `#[hermet::build_time]`: its body is compiled for the render program
//! only, and the Worker's build of the manifest still finds `built::load`. CI builds both, and looks for the text below
//! in the generated HTML and in the Wasm.

use hermet::{Markup, Result, TrustedHtml};

pub struct Built {
    body: TrustedHtml,
    /// Structured data (JSON-LD), written after the content
    data: Markup,
}
hermet::template!(Built, "pages/built.html");

#[hermet::build_time]
pub async fn load() -> Result<Option<Built>> {
    // Stands for a conversion (Markdown to HTML, for example): what it returns goes through the trusted HTML check
    let converted = "<p>HERMET_PRERENDER_WORKER_BUILT: checked by <code>built_html</code> at build time.</p>";
    let body = hermet::built_html(converted).map_err(worker::Error::RustError)?;
    let data = Markup::json_ld(&serde_json::json!({ "@context": "https://schema.org", "@type": "Article", "headline": "Converted at build time" }))?;
    Ok(Some(Built { body, data }))
}
