//! Client Islands of this test site.

/// Client Island "chart": a line chart of the points in its attributes, drawn by uPlot (`src/modules/uplot.js`).
pub struct ChartView {
    pub label: &'static str,
    /// The x values, separated by commas
    pub x: &'static str,
    /// The y values, in the same order
    pub y: &'static str,
}
hermet::template!(ChartView, "components/chart.html");
