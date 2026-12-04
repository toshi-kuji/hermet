//! Server Island "recommended for you": shows up to 4 products of the same kinds as those in the cart (a per-user part for measurement V12).
//! The cart is read through bindings() and the products through Shared (one database, two ways to read it). For guests and empty carts, it picks from the current product's kind.

use hermet::{GetDeps, Markup, Result, RouteParams, Session, Url};

use crate::{catalog, components::ProductLink};

pub struct RecommendView {
    heading: &'static str,
    items: Markup,
}
hermet::template!(RecommendView, "components/recommend.html");

/// The product kind (sample rule: the last digit of the id).
fn kind(id: &str) -> u32 {
    id.parse::<u32>().map_or(0, |n| n % 10)
}

pub async fn render(deps: GetDeps, session: Option<Session>, params: RouteParams) -> Result<RecommendView> {
    // Wired only on the product page, whose routes all have {id}
    let current = params.require("id")?.to_string();
    let cart = crate::api::cart::items(deps.bindings(), session.as_ref()).await?;
    let (heading, mut kinds): (&str, Vec<u32>) = if cart.is_empty() {
        ("Products of the same kind", vec![kind(&current)])
    } else {
        ("Recommended for you", cart.iter().map(|id| kind(id)).collect())
    };
    kinds.sort_unstable();
    kinds.dedup();
    let products = catalog::by_kinds(&deps.shared(), &kinds, &current, 4).await?;
    let items = Markup::each(products.into_iter().map(|p| ProductLink {
        url: Url::local(&format!("/products/{}", p.id)).expect("same-site path"),
        price: catalog::yen(p.price),
        name: p.name,
    }));
    Ok(RecommendView { heading, items })
}
