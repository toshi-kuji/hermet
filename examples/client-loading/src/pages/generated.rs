//! Two pages generated at build time (`Page::prerender`): `/generated/chart/` has the chart, `/generated/plain/` does not.

use hermet::{Markup, Result, RouteParams};

use crate::components::ChartView;

pub struct Generated {
    title: &'static str,
    body: Markup,
}
hermet::template!(Generated, "pages/generated.html");

/// The URLs to generate: passed to `Page::prerender` in the manifest
pub fn paths() -> Vec<String> {
    vec!["/generated/chart/".to_string(), "/generated/plain/".to_string()]
}

pub async fn load(params: RouteParams) -> Result<Option<Generated>> {
    Ok(match params.get("name").unwrap_or_default().as_ref() {
        "chart" => Some(Generated { title: "A generated page with the chart", body: Markup::of(&ChartView::sample()) }),
        "plain" => Some(Generated { title: "A generated page without the chart", body: Markup::empty() }),
        _ => None,
    })
}
