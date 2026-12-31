//! Products (the sample's shared data). A table of the shop's one database, read by pages through `Shared` (plan chapter 13, D27).
//! Only the administrator writes them (`db/migrations/DB/`). No form or API of this site writes them: that is this site's
//! choice, not a rule of Hermet (a handler could, through `bindings()`, and would then purge the pages that show them).

use hermet::{Result, Shared};

/// Binding name of the shop's D1 database. Declared with `App::shared_d1` in manifest.rs, so that pages' Loads may read it.
pub const DB: hermet::D1 = crate::bindings::DB;

#[derive(Debug, Clone, serde::Deserialize)]
struct Row {
    id: String,
    name: String,
    description: String,
    price: u32,
    in_stock: u32,
    is_new: u32,
}

#[derive(Debug, Clone)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub description: String,
    pub price: u32,
    pub in_stock: bool,
    pub new: bool,
}

impl From<Row> for Product {
    fn from(r: Row) -> Self {
        Product {
            id: r.id,
            name: r.name,
            description: r.description,
            price: r.price,
            in_stock: r.in_stock != 0,
            new: r.is_new != 0,
        }
    }
}

const COLUMNS: &str = "id, name, description, price, in_stock, is_new";

/// All products, in display order.
pub async fn all(shared: &Shared) -> Result<Vec<Product>> {
    let rows: Vec<Row> = shared
        .all(
            DB,
            &format!("SELECT {COLUMNS} FROM products ORDER BY sort"),
            &[],
        )
        .await?;
    Ok(rows.into_iter().map(Product::from).collect())
}

/// One product, or `None` if it does not exist.
pub async fn find(shared: &Shared, id: &str) -> Result<Option<Product>> {
    let row: Option<Row> = shared
        .first(
            DB,
            &format!("SELECT {COLUMNS} FROM products WHERE id = ?"),
            &[id.into()],
        )
        .await?;
    Ok(row.map(Product::from))
}

/// One product and its details (trusted HTML). Hermet checks the details against the allowlist when reading them (plan 10.3, D29).
pub async fn find_with_details(
    shared: &Shared,
    id: &str,
) -> Result<Option<(Product, hermet::TrustedHtml)>> {
    let row: Option<(Row, hermet::TrustedHtml)> = shared
        .first_html(
            DB,
            &format!("SELECT {COLUMNS}, details_html FROM products WHERE id = ?"),
            &[id.into()],
            "details_html",
        )
        .await?;
    Ok(row.map(|(r, html)| (Product::from(r), html)))
}

/// Up to `limit` in-stock products whose kind (the last digit of the id) is in `kinds`, excluding `except`.
pub async fn by_kinds(
    shared: &Shared,
    kinds: &[u32],
    except: &str,
    limit: u32,
) -> Result<Vec<Product>> {
    if kinds.is_empty() {
        return Ok(Vec::new());
    }
    let marks = vec!["?"; kinds.len()].join(", ");
    let sql = format!("SELECT {COLUMNS} FROM products WHERE CAST(id AS INTEGER) % 10 IN ({marks}) AND id != ? AND in_stock = 1 ORDER BY sort LIMIT {limit}");
    let mut params: Vec<worker::wasm_bindgen::JsValue> =
        kinds.iter().map(|k| (*k).into()).collect();
    params.push(except.into());
    let rows: Vec<Row> = shared.all(DB, &sql, &params).await?;
    Ok(rows.into_iter().map(Product::from).collect())
}

/// The products in `ids` (in no particular order).
pub async fn by_ids(shared: &Shared, ids: &[String]) -> Result<Vec<Product>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let marks = vec!["?"; ids.len()].join(", ");
    let params: Vec<worker::wasm_bindgen::JsValue> =
        ids.iter().map(|id| id.as_str().into()).collect();
    let rows: Vec<Row> = shared
        .all(
            DB,
            &format!("SELECT {COLUMNS} FROM products WHERE id IN ({marks})"),
            &params,
        )
        .await?;
    Ok(rows.into_iter().map(Product::from).collect())
}

/// Groups digits in threes, as in 1,280.
pub fn yen(price: u32) -> String {
    let s = price.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
