//! The page: the number and the form. The page's HTML is the same for everyone and cached; the number is shown by the
//! Server Island "count", which runs in the Gate for each request and asks the object.

pub struct HomeView;
hermet::template!(HomeView, "pages/home.html", islands { "count": crate::pages::home::count });

struct Count {
    count: u32,
}
hermet::template!(Count, "pages/home/count.html");

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView)
}

pub async fn count(deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<hermet::Markup> {
    Ok(hermet::Markup::of(&Count { count: crate::counter::read(&deps).await? }))
}
