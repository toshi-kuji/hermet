//! The home page, rendered on request (SSR): the manifest registers `load` at `/` with `.until_deploy()`.
//! The Worker calls `load` when the page is first asked for, and the HTML is cached until the next deploy.
//! This file has the view (what the HTML shows) and `load`, which makes it.

use hermet::{context, Markup, Result};

use crate::components::{visit, Counter};

/// One field for each `{…}` of `home.html`. `Markup` is HTML that another template has rendered.
pub struct HomeView {
    message: &'static str,
    steps: Markup,
    counter: Markup,
}
// Binds the type to its HTML, and the Server Island to its placeholder (data-island="visit")
hermet::template!(HomeView, "pages/home.html", islands { "visit": visit::render });

/// One item of the list. Only this page shows it, so its HTML is in `pages/home/` and its type is here.
struct Step {
    text: &'static str,
}
hermet::template!(Step, "pages/home/step.html");

/// `context::BundledPage` gives only the parts of the path (`ctx.params()`), so `load` can read only what is deployed
/// with the code. To read a database, take `context::Page` (it has `ctx.shared()` too) and choose `.cache(…)` in the
/// manifest.
/// `Ok(None)` would be a 404: for a page whose path has a part (`/posts/{id}`) and nothing by that name.
pub async fn load(_ctx: context::BundledPage) -> Result<Option<HomeView>> {
    let steps = [
        "Change this page: src/pages/home.rs and src/pages/home.html.",
        "Add a page: src/manifest.rs.",
        "Add a component: src/components/.",
    ];
    Ok(Some(HomeView {
        message: "Running on Hermet.",
        // Templates have no loop: Markup::each renders one Step for each item, one after another
        steps: Markup::each(steps.map(|text| Step { text })),
        // Markup::of renders one component
        counter: Markup::of(&Counter),
    }))
}
