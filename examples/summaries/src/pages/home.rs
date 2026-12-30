//! The page: the form, and the latest posts with their summaries. `load` reads them through `Shared` (one SELECT). It
//! cannot call the model: what a page receives has no `ai`.

use hermet::Markup;

pub struct HomeView {
    posts: Markup,
}
hermet::template!(HomeView, "pages/home.html");

/// One post of the table. What the visitor and the model wrote is text, and the template escapes it
pub struct PostCard {
    state: String,
    /// The summary, or what the page says in its place
    summary: String,
    text: String,
    label: String,
}
hermet::template!(PostCard, "pages/post_card.html");

/// What the page says for a state
pub fn label(state: &str, asked: u32) -> String {
    let times = if asked == 1 { "asked once".to_string() } else { format!("asked {asked} times") };
    match state {
        "done" => format!("Summarized ({times})"),
        "given up" => format!("Given up ({times})"),
        _ => "Waiting for the model".to_string(),
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize)]
struct Row {
    text: String,
    summary: Option<String>,
    state: String,
    asked: u32,
}

#[cfg(target_arch = "wasm32")]
pub async fn load(ctx: hermet::context::Page) -> hermet::Result<HomeView> {
    let rows = ctx.shared().all::<Row>(crate::bindings::POSTS, "SELECT text, summary, state, asked FROM posts ORDER BY id DESC LIMIT 20", &[]).await?;
    let posts = Markup::each(rows.into_iter().map(|r| PostCard { label: label(&r.state, r.asked), summary: r.summary.unwrap_or_else(|| "No summary.".to_string()), text: r.text, state: r.state }));
    Ok(HomeView { posts })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_state_of_the_table_has_its_label() {
        assert_eq!(super::label("waiting", 1), "Waiting for the model");
        assert_eq!(super::label("done", 1), "Summarized (asked once)");
        assert_eq!(super::label("given up", 3), "Given up (asked 3 times)");
    }
}
