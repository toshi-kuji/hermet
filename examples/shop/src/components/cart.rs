//! Server Island "cart". Runs in the Gate and streams after the Shared Renderer in the same response (plan chapter 8).
//! Only this part holds personal information. It is never cached.

use std::time::Duration;

use hermet::{context, Result};

pub struct CartView {
    greeting: String,
    count: usize,
    product_id: String,
}
hermet::template!(CartView, "components/cart.html");

pub async fn render(ctx: context::ServerIsland) -> Result<CartView> {
    // Sample: waits on purpose so you can see the Island arrive later
    // Only product 1, which the tests use, waits. Products 7 to 106, used for measurement (V12), do not
    // Wired only on the product page, whose routes all have {id}
    let id = ctx.params().require("id")?;
    if id == "1" {
        worker::Delay::from(Duration::from_millis(400)).await;
    }
    let greeting = match ctx.session() {
        Some(s) => format!("{}'s cart", s.user.id),
        None => "Guest cart".to_string(),
    };
    let count = crate::api::cart::items(ctx.bindings(), ctx.session())
        .await?
        .len();
    Ok(CartView {
        greeting,
        count,
        product_id: id.to_string(),
    })
}
