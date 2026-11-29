//! The front page: what the demo is, and links. The same until the next deploy.

pub struct Home;
hermet::template!(Home, "pages/home.html");

#[cfg(target_arch = "wasm32")]
pub async fn load(_params: hermet::RouteParams) -> hermet::Result<Option<Home>> {
    Ok(Some(Home))
}
