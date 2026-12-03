//! The page with a chart: a Client Island that draws with a library from `src/modules/`.

use hermet::{Markup, Result, RouteParams};

use crate::components::ChartView;

pub struct Chart {
    title: &'static str,
    chart: Markup,
}
hermet::template!(Chart, "pages/chart.html");

pub async fn load(_params: RouteParams) -> Result<Option<Chart>> {
    Ok(Some(Chart { title: "A chart drawn by a library", chart: Markup::of(&ChartView::sample()) }))
}
