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

/// Client Island "reveal": a button that shows and hides a text. Its JS is loaded when the pointer or the keyboard
/// focus first reaches it (`load="hover"` on its `<script>`).
pub struct RevealView {
    pub label: &'static str,
    pub text: &'static str,
}
hermet::template!(RevealView, "components/reveal.html");
