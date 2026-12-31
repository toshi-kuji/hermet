//! The cart. It has two entry points: a form (PRG) and a JSON API (plan chapter 12).
//! Both run in the Gate and are called only after Hermet has checked the Origin.
//!
//! The cart is user data, a table of the shop's one database, read and written through `Deps` (plan chapter 13, D27).
//! The logged-in user determines whose cart it is, so only logged-in users can use the cart.

use hermet::{
    context, login_location, ApiBody, Bindings, Deps, FormData, Json, LocalUrl, Redirect, Reject,
    Session, Url,
};
use serde::{Deserialize, Serialize};
use worker::{wasm_bindgen::JsValue, D1Database};

use crate::catalog;

/// Binding name of the shop's D1 database (the cart is the table cart_items in it).
pub const DB: hermet::D1 = crate::bindings::DB;
const MAX_ITEMS: u32 = 20;
/// How many can be added at once (the same range as the counter).
const MAX_QTY: u32 = 9;

fn db(deps: &Deps) -> Result<D1Database, Reject> {
    Ok(deps.bindings().d1(DB)?)
}

#[derive(Deserialize)]
struct Item {
    product_id: String,
}

#[derive(Deserialize)]
struct Count {
    n: u32,
}

/// The user's cart contents (product IDs, in the order added). Empty for guests.
pub async fn items(bindings: &Bindings, session: Option<&Session>) -> worker::Result<Vec<String>> {
    let Some(s) = session else {
        return Ok(Vec::new());
    };
    let rows: Vec<Item> = bindings
        .d1(DB)?
        .prepare("SELECT product_id FROM cart_items WHERE user_id = ? ORDER BY seq")
        .bind(&[JsValue::from(s.user.id.as_str())])?
        .all()
        .await?
        .results()?;
    Ok(rows.into_iter().map(|r| r.product_id).collect())
}

/// The quantity. 1 if not given; 400 unless it is an integer from 1 to 9.
fn quantity(value: Option<&str>) -> Result<u32, Reject> {
    match value {
        None => Ok(1),
        Some(v) => v
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=MAX_QTY).contains(n))
            .ok_or(Reject::BadRequest),
    }
}

/// What adding to the cart came to
enum Added {
    /// Added: the number of items now in the cart
    Count(u32),
    /// Nothing was added: the product is out of stock. The page the visitor pressed the button on was still the cached
    /// one from when it was in stock (the product page is cached for 5 minutes)
    SoldOut,
}

/// Adds `qty` of a product to the cart and returns the count. 400 for a product that does not exist; `SoldOut` for one that is out of stock. When there are too many items, the oldest are removed.
///
/// Adding, trimming to 20 items, and counting run in one transaction with a D1 batch. A failure partway rolls everything back, so
/// "the user got an error, but the product was added anyway" cannot happen.
/// If the response is lost and the user resends, however, it is added twice (the sample does not deduplicate with an operation ID).
async fn add_item(deps: &Deps, user: &str, product_id: &str, qty: u32) -> Result<Added, Reject> {
    // Products are only read here (through Shared)
    let product = catalog::find(&deps.shared(), product_id)
        .await?
        .ok_or(Reject::BadRequest)?;
    if !product.in_stock {
        return Ok(Added::SoldOut);
    }
    let db = db(deps)?;
    let results = db
        .batch(vec![
            // Insert qty rows in one statement (generate the numbers 1 to qty and make one row for each)
            db.prepare(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?3) \
                 INSERT INTO cart_items (user_id, product_id) SELECT ?1, ?2 FROM n",
            )
            .bind(&[user.into(), product_id.into(), qty.into()])?,
            db.prepare("DELETE FROM cart_items WHERE user_id = ?1 AND seq NOT IN (SELECT seq FROM cart_items WHERE user_id = ?1 ORDER BY seq DESC LIMIT ?2)")
                .bind(&[user.into(), MAX_ITEMS.into()])?,
            db.prepare("SELECT count(*) AS n FROM cart_items WHERE user_id = ?").bind(&[user.into()])?,
        ])
        .await?;
    let counts: Vec<Count> = results
        .last()
        .ok_or_else(|| {
            Reject::Internal(worker::Error::RustError(
                "D1 batch returned no results".into(),
            ))
        })?
        .results()?;
    Ok(Added::Count(counts.first().map_or(0, |c| c.n)))
}

/// Sends a guest to the login page (they return to `next` after logging in).
fn to_login(next: &str) -> Result<Redirect, Reject> {
    let login = Url::local("/login").expect("same-site path");
    Ok(Redirect::to(
        LocalUrl::new(&login_location(&login, next)).ok_or(Reject::BadRequest)?,
    ))
}

/// Form: `POST /cart/add` (product_id, qty) → 303 back to the product page. Guests go to the login page.
/// qty is sent by the quantity counter (a Client Island). 1 if missing.
///
/// A product that went out of stock after its page was cached: nothing is added, and the answer is the same 303 back
/// to the product page. That page may still be the cached one that offers the product, until its cache time ends (5
/// minutes, `Cache::Ttl(300)` in the manifest); then it says "sold out".
///
/// Nothing is purged here. Purging is for whoever changes the stock: the administrator's purge (`/admin/purge`), or the
/// tool that updates the products, which writes what to purge into `hermet_purge_queue` in the same transaction
/// (db/migrations/DB/0001_products.sql). This form can be sent by anyone logged in; a purge from it would let a
/// visitor use up the site's purge limit (a few a minute) and empty the cached lists at will. For two days it did
/// purge (2026-11-28, then at most once a minute per product; the production data has 17 sold-out products, so that
/// did not keep the limit either).
/// (Not a 422 with the page, `Reject::Invalid`: the product page's Islands need the product's ID, and a form's page
/// gets no path values. Before 2026-11-28 this was a bare 400.)
pub async fn add(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let id = form.get("product_id").ok_or(Reject::BadRequest)?;
    let back = LocalUrl::new(&format!("/products/{id}")).ok_or(Reject::BadRequest)?;
    let Some(s) = ctx.session() else {
        return to_login(back.as_str());
    };
    // Added or sold out, the visitor goes back to the product page
    add_item(&ctx, &s.user.id, id, quantity(form.get("qty"))?).await?;
    Ok(Redirect::to(back))
}

#[derive(Deserialize)]
pub struct AddRequest {
    product_id: String,
    #[serde(default)]
    qty: Option<u32>,
}

#[derive(Serialize)]
pub struct AddResponse {
    count: u32,
}

/// JSON API: `POST /api/cart` (`{"product_id":"1","qty":2}`; qty is optional) → `{"count":n}`. 401 for guests, 400 for a product that is sold out.
pub async fn add_json(
    ctx: context::LoggedInApiPost,
    body: ApiBody,
) -> Result<Json<AddResponse>, Reject> {
    let s = ctx.session();
    let req: AddRequest = body.json()?;
    let qty = quantity(req.qty.map(|n| n.to_string()).as_deref())?;
    // Sold out: 400. The buy form's script then sends the form itself (components/buy.html), and the form's handler
    // brings the visitor back to the product page
    let Added::Count(count) = add_item(&ctx, &s.user.id, &req.product_id, qty).await? else {
        return Err(Reject::BadRequest);
    };
    Ok(Json::new(AddResponse { count }))
}

fn back_to_cart() -> Redirect {
    Redirect::to(LocalUrl::new("/cart").expect("same-site path"))
}

/// Form: `POST /cart/remove` (product_id) → removes one of that product and returns to the cart.
pub async fn remove(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let Some(s) = ctx.session() else {
        return to_login("/cart");
    };
    let id = form.get("product_id").ok_or(Reject::BadRequest)?;
    // Remove the most recently added one
    db(&ctx)?
        .prepare("DELETE FROM cart_items WHERE seq = (SELECT max(seq) FROM cart_items WHERE user_id = ? AND product_id = ?)")
        .bind(&[s.user.id.as_str().into(), id.into()])?
        .run()
        .await?;
    Ok(back_to_cart())
}

/// Form: `POST /cart/clear` → empties the cart and returns to the cart.
pub async fn clear(ctx: context::Form, _form: FormData) -> Result<Redirect, Reject> {
    let Some(s) = ctx.session() else {
        return to_login("/cart");
    };
    db(&ctx)?
        .prepare("DELETE FROM cart_items WHERE user_id = ?")
        .bind(&[s.user.id.as_str().into()])?
        .run()
        .await?;
    Ok(back_to_cart())
}
