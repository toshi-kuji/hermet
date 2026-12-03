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

impl ChartView {
    /// The points are fixed: the checks are about how the JS loads, not about the data
    pub fn sample() -> Self {
        ChartView { label: "Requests per day", x: "1,2,3,4,5,6,7", y: "12,19,8,24,17,30,22" }
    }
}

/// Server Island "late-chart": returns the chart, after the page's `<head>` was sent without the chart's JS.
pub async fn late_chart(_deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<ChartView> {
    Ok(ChartView::sample())
}

/// Client Island "reveal": a button that shows and hides a text. Its JS is loaded when the pointer or the keyboard
/// focus first reaches it (`load="hover"` on its `<script>`).
pub struct RevealView {
    pub label: &'static str,
    pub text: &'static str,
}
hermet::template!(RevealView, "components/reveal.html");

/// Client Island "seen": its JS is loaded when the element comes near the part of the page on screen
/// (`load="visible"` on its `<script>`).
pub struct SeenView {
    pub text: &'static str,
}
hermet::template!(SeenView, "components/seen.html");

/// Server Island "late-seen": returns an `<x-seen>` after the page was sent, so the loader meets an element it did not
/// find in the page.
pub async fn late_seen(_deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<SeenView> {
    Ok(SeenView { text: "This element came from a Server Island." })
}

/// Client Island "narrow": its JS is loaded when a media query matches (`load="media (max-width: 600px)"` on its
/// `<script>`), and never on a screen it does not match.
pub struct NarrowView {
    pub text: &'static str,
}
hermet::template!(NarrowView, "components/narrow.html");
