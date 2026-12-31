//! The page: the form, and the latest posts with their summaries. `load` reads them through `Shared` (one SELECT). It
//! cannot call the model: what a page receives has no `ai`.

use hermet::Markup;

const TEXT_ERROR_ID: &str = "text-error";

#[cfg(target_arch = "wasm32")]
const LATEST_POSTS_SQL: &str =
    "SELECT text, summary, state, asked FROM posts ORDER BY id DESC LIMIT 20";

pub struct HomeView {
    text: String,
    text_invalid: &'static str,
    text_described_by: String,
    error: Markup,
    posts: Markup,
}
hermet::template!(HomeView, "pages/home.html");

struct FieldError {
    id: &'static str,
    message: String,
}
hermet::template!(FieldError, "pages/home/error.html");

impl HomeView {
    /// The initial page with an empty form and no error.
    pub fn fresh(posts: Markup) -> Self {
        HomeView {
            text: String::new(),
            text_invalid: "false",
            text_described_by: String::new(),
            error: Markup::empty(),
            posts,
        }
    }

    /// The page shown again (422) with what the visitor typed and why it was refused.
    pub fn refused(text: &str, message: &str, posts: Markup) -> Self {
        HomeView {
            text: text.to_string(),
            text_invalid: "true",
            text_described_by: TEXT_ERROR_ID.to_string(),
            error: Markup::of(&FieldError {
                id: TEXT_ERROR_ID,
                message: message.to_string(),
            }),
            posts,
        }
    }
}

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
    let times = if asked == 1 {
        "asked once".to_string()
    } else {
        format!("asked {asked} times")
    };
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
fn render_posts(rows: Vec<Row>) -> Markup {
    Markup::each(rows.into_iter().map(|r| PostCard {
        label: label(&r.state, r.asked),
        summary: r.summary.unwrap_or_else(|| "No summary.".to_string()),
        text: r.text,
        state: r.state,
    }))
}

#[cfg(target_arch = "wasm32")]
pub async fn latest_posts(db: &worker::D1Database) -> Result<Markup, worker::Error> {
    let rows = db.prepare(LATEST_POSTS_SQL).all().await?.results::<Row>()?;
    Ok(render_posts(rows))
}

#[cfg(target_arch = "wasm32")]
pub async fn load(ctx: hermet::context::Page) -> hermet::Result<HomeView> {
    let rows = ctx
        .shared()
        .all::<Row>(crate::bindings::POSTS, LATEST_POSTS_SQL, &[])
        .await?;
    Ok(HomeView::fresh(render_posts(rows)))
}

#[cfg(test)]
mod tests {
    use hermet::{Markup, Template};

    use super::HomeView;

    #[test]
    fn every_state_of_the_table_has_its_label() {
        assert_eq!(super::label("waiting", 1), "Waiting for the model");
        assert_eq!(super::label("done", 1), "Summarized (asked once)");
        assert_eq!(super::label("given up", 3), "Given up (asked 3 times)");
    }

    #[test]
    fn fresh_and_refused_views_render_accessible_error_state() {
        let fresh = HomeView::fresh(Markup::empty()).to_html();
        assert!(
            fresh.contains(r#"aria-invalid="false" aria-describedby="""#),
            "{fresh}"
        );
        assert!(!fresh.contains(r#"role="alert""#), "{fresh}");

        let refused = HomeView::refused(
            "<b>too long</b>",
            "The post is too long: shorten it to 2000 characters or fewer.",
            Markup::empty(),
        )
        .to_html();
        assert!(refused.contains(r#"aria-invalid="true" aria-describedby="text-error">&lt;b&gt;too long&lt;/b&gt;</textarea>"#), "{refused}");
        assert!(refused.contains(r#"<p class="field-error" id="text-error" role="alert">The post is too long: shorten it to 2000 characters or fewer.</p>"#), "{refused}");
    }
}
