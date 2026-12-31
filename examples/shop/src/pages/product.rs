//! The product page. It runs in the Shared Renderer, and Workers Cache shares the HTML.
//! The Load gets only Shared and RouteParams. It cannot reach the Request, cookies, or the user (plan 5.5).

use hermet::{context, Markup, PageBody, Result, TrustedHtml};

use crate::{
    catalog,
    components::{badges, framed, BuyForm, CounterView, PageView, Toc},
};

pub struct ProductView {
    name: String,
    description: String,
    /// Product details (trusted HTML; can only be created from Shared)
    details: TrustedHtml,
    /// Table of contents for the details (a Light DOM Client Island)
    toc: Markup,
    price: String,
    badges: Markup,
    buy: Markup,
    rendered_at: String,
}
// The page's Server Islands, wired to the placeholders in product.html. The macro checks both lists match (prototype)
hermet::template!(ProductView, "pages/product.html", islands {
    "cart": crate::components::cart::render,
    "recommend": crate::components::recommend::render,
    "recent": crate::components::recent::render,
});

/// Shown when the product is out of stock (pages/product/sold_out.html: only this page renders it).
struct SoldOut;
hermet::template!(SoldOut, "pages/product/sold_out.html");

impl PageView for ProductView {
    fn title(&self) -> String {
        self.name.clone()
    }
}

/// The page body: the Load, in the shared frame. The Server Islands come with the view (`islands { … }` above) and the
/// frame (its header).
pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

pub async fn load(ctx: context::Page) -> Result<Option<ProductView>> {
    let Some((p, details)) =
        catalog::find_with_details(ctx.shared(), ctx.params().require("id")?).await?
    else {
        return Ok(None);
    };
    // Show the form only when in stock (branching is written in Rust; option A in plan 10.2)
    let buy = if p.in_stock {
        Markup::of(&BuyForm {
            id: p.id.clone(),
            counter: Markup::of(&CounterView { label: "Quantity" }),
        })
    } else {
        Markup::of(&SoldOut)
    };
    let view = ProductView {
        price: catalog::yen(p.price),
        badges: badges(&p),
        name: p.name,
        description: p.description,
        details,
        toc: Markup::of(&Toc),
        buy,
        // A value for checking: it stays the same while the cache HITs and changes after a purge
        rendered_at: worker::Date::now().to_string(),
    };
    Ok(Some(view))
}
