//! The contact page. `load` takes nothing, so the page can be cached until the next deploy (`.until_deploy()`).

pub struct HomeView {
    /// The form, with its review step (a Client Island)
    form: hermet::Markup,
}
hermet::template!(HomeView, "pages/home.html");

impl HomeView {
    /// The page around a form: the empty one for `load`, the refused one when the form's handler shows the page again
    pub fn with(form: crate::components::ContactFormView) -> HomeView {
        HomeView {
            form: hermet::Markup::of(&form),
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<HomeView> {
    Ok(HomeView::with(crate::components::ContactFormView::of(
        &<crate::contact::ContactInput as hermet::FormInput>::blank(),
    )))
}
