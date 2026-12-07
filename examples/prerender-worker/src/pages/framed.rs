//! A page in the layout, generated at build time: `Page::at("/framed", framed::load).layout(layout).prerender()`. Its
//! view is a fragment (`framed.html`); the layout makes the document. Neither this `load` nor its template is in the
//! Worker: CI looks for the text below in the generated HTML and in the Wasm.

use hermet::{Result, RouteParams};

pub struct Framed {
    body: &'static str,
}
hermet::template!(Framed, "pages/framed.html");

pub async fn load(_params: RouteParams) -> Result<Option<Framed>> {
    Ok(Some(Framed { body: "HERMET_PRERENDER_WORKER_FRAMED: a page in the layout, rendered natively at build time." }))
}
