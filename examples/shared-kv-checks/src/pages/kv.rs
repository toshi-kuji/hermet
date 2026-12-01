//! The check pages. Their loads run in the Renderer and get only `Shared` and the route parameters.

#[cfg(target_arch = "wasm32")]
use hermet::{BundledPageBody, PageBody, Result, RouteParams, Shared};
use hermet::TrustedHtml;

#[cfg(target_arch = "wasm32")]
use crate::bindings::{NOTICES, OTHER};

/// A value read from the shared-data KV, as text. A key that is not there shows `NONE`.
pub struct Value {
    pub value: String,
}
hermet::template!(Value, "pages/value.html");

/// Trusted HTML read from the shared-data KV.
pub struct Html {
    pub html: TrustedHtml,
}
hermet::template!(Html, "pages/html.html");

/// The page with the Server Island.
pub struct Island;
#[cfg(target_arch = "wasm32")]
hermet::template!(Island, "pages/island.html", islands { "gate-probe": crate::components::gate_probe, "login-link": crate::components::login_link });

#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize)]
struct Notice {
    title: String,
    n: u32,
}

/// `/kv/{kind}/{key}`: kind is text, json or bytes. An error from `Shared` is returned as it is (the page becomes a 500).
#[cfg(target_arch = "wasm32")]
pub async fn load(shared: Shared, params: RouteParams) -> Result<Option<Value>> {
    let key = params.get("key").unwrap_or_default();
    let value = match params.get("kind").unwrap_or_default().as_ref() {
        "text" => shared.kv_text(NOTICES, &key).await?,
        "json" => shared.kv_json::<Notice>(NOTICES, &key).await?.map(|n| format!("title={} n={}", n.title, n.n)),
        "bytes" => shared.kv_bytes(NOTICES, &key).await?.map(|b| format!("{} bytes: {}", b.len(), b.iter().map(|x| format!("{x:02x}")).collect::<String>())),
        _ => return Ok(None),
    };
    Ok(Some(Value { value: value.unwrap_or_else(|| "NONE".to_string()) }))
}

/// `/html/{key}`: the value as trusted HTML. A key that is not there is a 404 (a site cannot make a `TrustedHtml` itself).
#[cfg(target_arch = "wasm32")]
pub async fn load_html(shared: Shared, params: RouteParams) -> Result<Option<Html>> {
    let key = params.get("key").unwrap_or_default();
    Ok(shared.kv_html(NOTICES, &key).await?.map(|html| Html { html }))
}

/// `/undeclared`: reads a KV the manifest did not declare with `App::shared_kv` (must be an error).
#[cfg(target_arch = "wasm32")]
pub async fn load_undeclared(shared: Shared, _params: RouteParams) -> Result<Option<Value>> {
    let value = shared.kv_text(OTHER, "text").await?;
    Ok(Some(Value { value: value.unwrap_or_else(|| "NONE".to_string()) }))
}

/// `/form-done`: where the form redirects (its result is in the query, which the test reads from the Location header).
#[cfg(target_arch = "wasm32")]
pub async fn load_done(_params: RouteParams) -> Result<Option<Value>> {
    Ok(Some(Value { value: "form done".to_string() }))
}

#[cfg(target_arch = "wasm32")]
async fn load_island(_params: RouteParams) -> Result<Option<Island>> {
    Ok(Some(Island))
}

#[cfg(target_arch = "wasm32")]
pub fn island_page() -> BundledPageBody<Island> {
    PageBody::bundled(load_island)
}
