//! The Server Island of the page that cannot be prerendered.

/// What the Island renders: a fragment without placeholders (what an Island returns).
pub struct Hello;
hermet::template!(Hello, "components/hello.html");

#[cfg(target_arch = "wasm32")]
pub async fn hello(_deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<Hello> {
    Ok(Hello)
}
