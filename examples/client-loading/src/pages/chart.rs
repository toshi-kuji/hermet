//! The page with a chart: a Client Island that draws with a library from `src/modules/`.

use hermet::{Markup, Result, RouteParams};

use crate::components::ChartView;

pub struct Chart {
    title: &'static str,
    chart: Markup,
}
hermet::template!(Chart, "pages/chart.html");

pub async fn load(_params: RouteParams) -> Result<Option<Chart>> {
    // The points are fixed: the check is about how the library loads, not about the data
    let chart = Markup::of(&ChartView { label: "Requests per day", x: "1,2,3,4,5,6,7", y: "12,19,8,24,17,30,22" });
    Ok(Some(Chart { title: "A chart drawn by a library", chart }))
}
