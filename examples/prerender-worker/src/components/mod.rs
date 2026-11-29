//! Client Islands of this sample.

/// Client Island "greet": a button that writes a greeting next to itself in the browser (the HTML and JS are in
/// greet.html; Rust holds only the view type). Its JS is served from Static Assets like any Client Island's.
pub struct GreetView {
    pub label: &'static str,
}
hermet::template!(GreetView, "components/greet.html");
