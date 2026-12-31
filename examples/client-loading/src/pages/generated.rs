//! Two pages generated at build time (`Page::prerender_each`): `/generated/chart/` has the chart, `/generated/plain/` does not.

use hermet::{context, Markup, Result};

use crate::components::ChartView;

pub struct Generated {
    title: &'static str,
    body: Markup,
}
hermet::template!(Generated, "pages/generated.html");

/// The URLs to generate: passed to `Page::prerender_each` in the manifest
pub fn paths() -> Vec<String> {
    vec![
        "/generated/chart/".to_string(),
        "/generated/plain/".to_string(),
    ]
}

pub async fn load(ctx: context::BundledPage) -> Result<Option<Generated>> {
    Ok(match ctx.params().require("name")? {
        "chart" => Some(Generated {
            title: "A generated page with the chart",
            body: Markup::of(&ChartView::sample()),
        }),
        "plain" => Some(Generated {
            title: "A generated page without the chart",
            body: Markup::empty(),
        }),
        _ => None,
    })
}
