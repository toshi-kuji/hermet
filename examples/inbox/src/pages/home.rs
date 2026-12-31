//! The page: the latest messages by number, size and state. It is public, so it shows nothing that a message says.

use hermet::Markup;

pub struct HomeView {
    address: &'static str,
    messages: Markup,
}
hermet::template!(HomeView, "pages/home.html");

/// One message of the table
pub struct MessageRow {
    id: u32,
    size: u32,
    state: String,
    label: &'static str,
}
hermet::template!(MessageRow, "pages/message_row.html");

#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize)]
struct Row {
    id: u32,
    size: u32,
    state: String,
}

#[cfg(target_arch = "wasm32")]
pub async fn load(ctx: hermet::context::Page) -> hermet::Result<HomeView> {
    let rows = ctx
        .shared()
        .all::<Row>(
            crate::bindings::DB,
            "SELECT id, size, state FROM messages ORDER BY id DESC LIMIT 20",
            &[],
        )
        .await?;
    let messages = Markup::each(rows.into_iter().map(|r| MessageRow {
        id: r.id,
        size: r.size,
        label: crate::inbox::state_label(&r.state),
        state: r.state,
    }));
    Ok(HomeView {
        address: crate::inbox::ADDRESS,
        messages,
    })
}
