//! The Server Island of the pages that cannot be prerendered, and the layout that wires it.

/// What the Island renders: a fragment without placeholders (what an Island returns).
pub struct Hello;
hermet::template!(Hello, "components/hello.html");

pub async fn hello(_deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<Hello> {
    Ok(Hello)
}

/// A layout that wires the Server Island. A page in it has none of its own, and still cannot be prerendered.
pub struct Layout {
    main: hermet::PageMarkup,
}
hermet::template!(Layout, "components/layout.html", islands { "hello": hello });

pub fn layout<V: hermet::Template>(main: hermet::PageMain<V>) -> Layout {
    Layout { main: main.into_markup() }
}
