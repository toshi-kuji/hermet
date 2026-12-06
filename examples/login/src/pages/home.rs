//! The top page: what the sample is, and the two links.

pub struct HomeView;
hermet::template!(HomeView, "pages/home.html");

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView)
}
