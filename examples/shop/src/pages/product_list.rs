//! The product list. The same HTML for everyone (shared for the TTL).
//!
//! `/products` (the main entry point), `/products/all` (everything), `/products/in-stock` (in-stock only). All are public pages anyone may view.
//! `/products` and `/products/all` have the same content; only the main entry point `/products` has `redirect_with` (plan 5.7, D30).
//! If a logged-in user chose "Show only in-stock products by default", then when they open `/products`,
//! the Gate redirects them to `/products/in-stock` before calling the Shared Renderer (`prefer_list`; plan 5.7, D30).

use hermet::{context, Go, Markup, PageBody, Result, RouteParams, Session, Shared, Url};

use crate::{
    catalog,
    components::{badges, framed, PageView},
};

pub struct ProductListView {
    heading: String,
    rows: Markup,
    rendered_at: String,
}
hermet::template!(ProductListView, "pages/product_list.html");

/// One row of the list (pages/product_list/row.html: only this page renders it).
struct ProductRow {
    url: hermet::Url,
    name: String,
    price: String,
    badges: Markup,
}
hermet::template!(ProductRow, "pages/product_list/row.html");

impl PageView for ProductListView {
    fn title(&self) -> String {
        self.heading.clone()
    }
}

/// Session setting key. The value is `in-stock` or `all` (written by the `/settings/list` form).
pub const LIST_SETTING: &str = "list";

/// The page body: the Load and the Server Islands (plan 5.4).
pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

/// The list of in-stock products only.
pub fn in_stock_page() -> PageBody {
    framed(PageBody::new(load_in_stock))
}

/// The `redirect_with` of `/products`. Runs in the Gate before the Shared Renderer is called. It reads only the session setting (not the database).
pub fn prefer_list(session: Option<&Session>, _params: &RouteParams) -> Go {
    match session.and_then(|s| s.value(LIST_SETTING)) {
        Some("in-stock") => Go::to("/products/in-stock"),
        _ => Go::Stay,
    }
}

pub async fn load(ctx: context::Page) -> Result<Option<ProductListView>> {
    view(ctx.shared(), "Products", false).await
}

pub async fn load_in_stock(ctx: context::Page) -> Result<Option<ProductListView>> {
    view(ctx.shared(), "In-stock products", true).await
}

async fn view(
    shared: &Shared,
    heading: &str,
    in_stock_only: bool,
) -> Result<Option<ProductListView>> {
    let products = catalog::all(shared)
        .await?
        .into_iter()
        .filter(|p| !in_stock_only || p.in_stock);
    let rows = Markup::each(products.map(|p| ProductRow {
        url: Url::local(&format!("/products/{}", p.id)).expect("same-site path"),
        price: catalog::yen(p.price),
        badges: badges(&p),
        name: p.name,
    }));
    let view = ProductListView {
        heading: heading.to_string(),
        rows,
        rendered_at: worker::Date::now().to_string(),
    };
    Ok(Some(view))
}
