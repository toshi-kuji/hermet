//! Server Island "cart contents": quantity and subtotal per product, the total, and buttons to remove one or empty the cart.

use hermet::{context, Markup, Result, Url};

use crate::catalog;

struct Empty;
hermet::template!(Empty, "components/cart_detail/empty.html");

struct Table {
    rows: Markup,
    count: usize,
    total: String,
    total_raw: u32,
}
hermet::template!(Table, "components/cart_detail/table.html");

struct Guest;
hermet::template!(Guest, "components/cart_detail/guest.html");

struct Row {
    id: String,
    url: Url,
    name: String,
    price: String,
    qty: usize,
    subtotal: String,
}
hermet::template!(Row, "components/cart_detail/row.html");

pub async fn render(ctx: context::ServerIsland) -> Result<Markup> {
    // The cart belongs to the logged-in user (the table cart_items)
    if ctx.session().is_none() {
        return Ok(Markup::of(&Guest));
    }
    // Count per product, keeping the order in which items were added
    // Products are read through Shared (read-only), from the same database
    let shared = ctx.shared();
    let mut lines: Vec<(catalog::Product, usize)> = Vec::new();
    for id in crate::api::cart::items(ctx.bindings(), ctx.session()).await? {
        if let Some((_, n)) = lines.iter_mut().find(|(q, _)| q.id == id) {
            *n += 1;
            continue;
        }
        let Some(p) = catalog::find(&shared, &id).await? else {
            continue;
        };
        match lines.iter_mut().find(|(q, _)| q.id == p.id) {
            Some((_, n)) => *n += 1,
            None => lines.push((p, 1)),
        }
    }
    if lines.is_empty() {
        return Ok(Markup::of(&Empty));
    }
    let total: u32 = lines.iter().map(|(p, n)| p.price * *n as u32).sum();
    let count = lines.iter().map(|(_, n)| n).sum();
    let rows = Markup::each(lines.into_iter().map(|(p, n)| Row {
        url: Url::local(&format!("/products/{}", p.id)).expect("same-site path"),
        id: p.id,
        name: p.name,
        price: catalog::yen(p.price),
        qty: n,
        subtotal: catalog::yen(p.price * n as u32),
    }));
    Ok(Markup::of(&Table {
        rows,
        count,
        total: catalog::yen(total),
        total_raw: total,
    }))
}
