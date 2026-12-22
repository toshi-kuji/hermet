//! Server Island "recently viewed": shows up to 5 products the user opened recently and adds the current product to the history (a per-user part for measurement V12).
//! The history is user data (the table recent_views). Not shown to guests.

use hermet::{GetDeps, Markup, Result, RouteParams, Session, Url};
use worker::wasm_bindgen::JsValue;

use crate::{catalog, components::ProductLink};

struct List {
    items: Markup,
}
hermet::template!(List, "components/recent/list.html");

struct Guest;
hermet::template!(Guest, "components/recent/guest.html");

#[derive(serde::Deserialize)]
struct Row {
    product_id: String,
}

pub async fn render(deps: GetDeps, session: Option<Session>, params: RouteParams) -> Result<Markup> {
    let Some(s) = session else { return Ok(Markup::of(&Guest)) };
    // Wired on the product page and on /checks/island-twice/{id}: every route it runs on has {id}
    let current = params.require("id")?.to_string();
    let db = deps.bindings().d1(crate::api::cart::DB)?;
    let user = JsValue::from(s.user.id.as_str());
    // Islands start at the same time as the Shared Renderer, so this runs even when the page is a 404 (Hermet discards the result).
    // To avoid recording products that do not exist, check that the product exists in parallel with reading the history
    let shared = deps.shared();
    let history = async {
        let rows: Vec<Row> = db
            .prepare("SELECT product_id FROM recent_views WHERE user_id = ?1 AND product_id != ?2 GROUP BY product_id ORDER BY max(seq) DESC LIMIT 5")
            .bind(&[user.clone(), JsValue::from(current.as_str())])?
            .all()
            .await?
            .results()?;
        Ok::<_, worker::Error>(rows)
    };
    let (rows, exists) = futures_util::future::join(history, catalog::find(&shared, &current)).await;
    let rows = rows?;
    // Add the current product after reading (the current product is not shown under "recently viewed")
    if exists?.is_some() {
        db.prepare("INSERT INTO recent_views (user_id, product_id) VALUES (?, ?)").bind(&[user, JsValue::from(current.as_str())])?.run().await?;
    }
    let ids: Vec<String> = rows.into_iter().map(|r| r.product_id).collect();
    let products = catalog::by_ids(&shared, &ids).await?;
    let items = Markup::each(ids.iter().filter_map(|id| products.iter().find(|p| &p.id == id)).map(|p| ProductLink {
        url: Url::local(&format!("/products/{}", p.id)).expect("same-site path"),
        price: catalog::yen(p.price),
        name: p.name.clone(),
    }));
    Ok(Markup::of(&List { items }))
}
