//! The page without a chart.

use hermet::{Result, RouteParams};

pub struct Home {
    title: &'static str,
}
hermet::template!(Home, "pages/home.html");

pub async fn load(_params: RouteParams) -> Result<Option<Home>> {
    Ok(Some(Home { title: "Client loading checks" }))
}
