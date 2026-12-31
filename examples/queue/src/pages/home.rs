//! The page: the form, and the latest jobs with their states. `load` reads the jobs through `Shared` (one SELECT).

use hermet::Markup;

pub struct HomeView {
    jobs: Markup,
}
hermet::template!(HomeView, "pages/home.html");

/// One job of the table
pub struct JobRow {
    id: u32,
    kind: String,
    state: String,
    label: &'static str,
    deliveries: u32,
}
hermet::template!(JobRow, "pages/job_row.html");

#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize)]
struct Row {
    id: u32,
    kind: String,
    state: String,
    deliveries: u32,
}

#[cfg(target_arch = "wasm32")]
pub async fn load(ctx: hermet::context::Page) -> hermet::Result<HomeView> {
    let rows = ctx
        .shared()
        .all::<Row>(
            crate::bindings::LOG,
            "SELECT id, kind, state, deliveries FROM jobs ORDER BY id DESC LIMIT 20",
            &[],
        )
        .await?;
    let jobs = Markup::each(rows.into_iter().map(|r| JobRow {
        id: r.id,
        label: crate::jobs::state_label(&r.state),
        kind: r.kind,
        state: r.state,
        deliveries: r.deliveries,
    }));
    Ok(HomeView { jobs })
}
