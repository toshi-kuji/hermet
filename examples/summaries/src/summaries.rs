//! The posts and their summaries: the queue's message, what the model is sent and what it answers, the form's handler and
//! the two consumers.
//!
//! The form saves the post, sends its number to the queue and answers. The model is asked in the consumer: an answer takes
//! seconds, and a call that fails is made again by the queue.
use serde::{Deserialize, Serialize};

/// The model. Cloudflare retires models from time to time (a call then fails with 5028); the list of those it has:
/// <https://developers.cloudflare.com/workers-ai/models/>
pub const MODEL: &str = "@cf/google/gemma-4-26b-a4b-it";

/// How many posts the table keeps (the page shows them all)
pub const KEPT: u32 = 20;

/// The longest post, in the units `maxlength` of the page's `<textarea>` counts (UTF-16). What is sent to a model is
/// billed by its length
pub const LONGEST: usize = 2000;

/// The most the model may write, in tokens: what it answers is billed too
const MOST_TOKENS: u32 = 1000;

/// A message: the number of the post's row
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Post {
    pub id: u32,
}

/// Why a post was not accepted.
#[derive(Debug, PartialEq, Eq)]
pub enum PostError {
    Empty,
    TooLong,
}

impl PostError {
    pub fn message(&self) -> &'static str {
        match self {
            PostError::Empty => "Enter a post (spaces alone do not count).",
            PostError::TooLong => "The post is too long: shorten it to 2000 characters or fewer.",
        }
    }
}

/// The post as it is saved, or why it was not accepted.
pub fn accepted(text: &str) -> Result<String, PostError> {
    // A browser sends each line break of a <textarea> as two characters and counts it as one
    let text = text.replace("\r\n", "\n");
    let text = text.trim();
    if text.is_empty() {
        return Err(PostError::Empty);
    }
    if text.encode_utf16().count() > LONGEST {
        return Err(PostError::TooLong);
    }
    Ok(text.to_string())
}

/// What the model is sent (the input of the model's page at Cloudflare; Hermet has no types for models).
#[derive(Serialize)]
pub struct Input<'a> {
    messages: [Message<'a>; 2],
    max_completion_tokens: u32,
    chat_template_kwargs: Thinking,
}

/// This model writes its reasoning before the answer unless it is told not to. The reasoning is billed as output and
/// counts toward `max_completion_tokens`, and a summary does not need it
#[derive(Serialize)]
struct Thinking {
    enable_thinking: bool,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a str,
}

/// A visitor wrote the post, and it may hold instructions of its own. They can change what the summary says and nothing
/// else: the model has no tools here, and its answer is saved and shown as text.
pub fn input(post: &str) -> Input<'_> {
    Input {
        messages: [
            Message { role: "system", content: "Summarize the user's text in one sentence, in the language it is written in. Answer with the sentence only." },
            Message { role: "user", content: post },
        ],
        max_completion_tokens: MOST_TOKENS,
        chat_template_kwargs: Thinking { enable_thinking: false },
    }
}

/// What the model answers, as far as this site reads it.
#[derive(Deserialize)]
pub struct Answer {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Written,
}

#[derive(Deserialize)]
struct Written {
    content: Option<String>,
}

impl Answer {
    /// The text the model wrote. `None` when there is none.
    pub fn text(self) -> Option<String> {
        let text = self.choices.into_iter().next()?.message.content?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

/// `POST /`: saves the post, sends its number to the queue, and sends the browser back to the page (303).
///
/// The row is added before the message is sent. If the send fails, the answer is 500 and the post stays "waiting".
#[cfg(target_arch = "wasm32")]
pub async fn add(
    ctx: hermet::context::Form,
    form: hermet::FormData,
) -> Result<hermet::Redirect, hermet::Reject> {
    use crate::bindings::{JOBS, POSTS};
    let raw = form.get("text").unwrap_or_default();
    let db = ctx.bindings().d1(POSTS)?;
    let text = match accepted(raw) {
        Ok(text) => text,
        Err(error) => {
            let posts = crate::pages::home::latest_posts(&db).await?;
            let view = crate::pages::home::HomeView::refused(raw, error.message(), posts);
            return Err(hermet::Reject::Invalid(hermet::InvalidPage::of(&view)));
        }
    };
    let results = db
        .batch(vec![
            db.prepare("INSERT INTO posts (text) VALUES (?1) RETURNING id")
                .bind(&[text.into()])?,
            // The table keeps the latest KEPT posts
            db.prepare("DELETE FROM posts WHERE id <= (SELECT MAX(id) FROM posts) - ?1")
                .bind(&[KEPT.into()])?,
        ])
        .await?;
    let added = results[0].results::<Post>()?;
    ctx.queue(JOBS)?.send_batch(added).await?;
    Ok(hermet::Redirect::to(
        hermet::LocalUrl::new("/").ok_or(hermet::Reject::BadRequest)?,
    ))
}

/// The post as one attempt took it
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
struct Taken {
    text: String,
    asked: u32,
}

/// The consumer of the queue (`SUMMARIZE`): asks the model for the summary and saves it. An error has Cloudflare deliver
/// the message again; after the consumer's retries are used up it moves to the dead letter queue, where `give_up`
/// receives it.
///
/// Cloudflare can deliver a message more than once, also while the first delivery is still at work, and a second call
/// would be billed too. So one attempt at a time holds the post (`claim`).
#[cfg(target_arch = "wasm32")]
pub async fn summarize(ctx: hermet::context::Queue, post: Post) -> Result<(), hermet::Retry> {
    use crate::claim;
    let db = ctx.bindings().d1(crate::bindings::POSTS)?;
    let taken: Option<Taken> = db
        .prepare(claim::TAKE)
        .bind(&[post.id.into(), claim::SECONDS.into()])?
        .first(None)
        .await?;
    let Some(Taken { text, asked }) = taken else {
        // Finished, or gone (the table keeps the latest 20): nothing is left to do. Held by another attempt: come back
        // later, in case that one does not finish
        return match db
            .prepare(claim::WAITS)
            .bind(&[post.id.into()])?
            .first::<Post>(None)
            .await?
        {
            Some(_) => Err(hermet::Retry::because(format!(
                "another delivery is asking the model for post {}",
                post.id
            ))),
            None => Ok(()),
        };
    };
    match ask(&ctx, &text).await {
        Ok(summary) => {
            db.prepare(claim::SAVE)
                .bind(&[post.id.into(), asked.into(), summary.into()])?
                .run()
                .await?;
            Ok(())
        }
        Err(why) => {
            // If this fails, the post is free again when its minute is over
            let _ = db
                .prepare(claim::RELEASE)
                .bind(&[post.id.into(), asked.into()])?
                .run()
                .await;
            Err(why)
        }
    }
}

/// One call to the model. It is billed.
#[cfg(target_arch = "wasm32")]
async fn ask(ctx: &hermet::context::Queue, text: &str) -> Result<String, hermet::Retry> {
    let answer: Answer = ctx.ai(crate::bindings::AI)?.run(MODEL, input(text)).await?;
    answer
        .text()
        .ok_or_else(|| hermet::Retry::because("the model wrote nothing"))
}

/// The consumer of the dead letter queue (`GIVEN_UP`): marks the post as given up, unless it has its summary.
#[cfg(target_arch = "wasm32")]
pub async fn give_up(ctx: hermet::context::Queue, post: Post) -> Result<(), hermet::Retry> {
    let db = ctx.bindings().d1(crate::bindings::POSTS)?;
    db.prepare("UPDATE posts SET state = 'given up' WHERE id = ?1 AND state = 'waiting'")
        .bind(&[post.id.into()])?
        .run()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_post_is_trimmed_and_has_a_longest_length() {
        assert_eq!(accepted(" one\r\ntwo \r\n").as_deref(), Ok("one\ntwo"));
        assert_eq!(accepted(" \r\n "), Err(PostError::Empty));
        // Counted as the browser counts: a line break is one, a character outside the BMP two
        assert!(accepted(&"a\r\n".repeat(LONGEST / 2)).is_ok());
        assert!(accepted(&"😀".repeat(LONGEST / 2)).is_ok());
        assert_eq!(accepted(&"a".repeat(LONGEST + 1)), Err(PostError::TooLong));
        assert_eq!(
            accepted(&format!("{}a", "😀".repeat(LONGEST / 2))),
            Err(PostError::TooLong)
        );
        assert_ne!(PostError::Empty.message(), PostError::TooLong.message());
        assert!(PostError::TooLong.message().contains(&LONGEST.to_string()));
        assert!(include_str!("pages/home.html").contains(&format!("maxlength=\"{LONGEST}\"")));
    }

    #[test]
    fn the_answer_is_the_text_the_model_wrote() {
        let text = |json: &str| serde_json::from_str::<Answer>(json).unwrap().text();
        assert_eq!(text(r#"{"id":"x","choices":[{"index":0,"message":{"role":"assistant","content":" A summary.\n"}}],"usage":{}}"#).as_deref(), Some("A summary."));
        assert_eq!(
            text(r#"{"choices":[{"message":{"role":"assistant","content":null}}]}"#),
            None
        );
        assert_eq!(
            text(r#"{"choices":[{"message":{"role":"assistant","content":" "}}]}"#),
            None
        );
        assert_eq!(text(r#"{"choices":[]}"#), None);
    }

    /// The answers for `hermet dev` are for the model the site calls
    #[test]
    fn dev_ai_json_answers_for_the_model() {
        let answers: serde_json::Value =
            serde_json::from_str(include_str!("../dev/ai.json")).unwrap();
        assert!(answers[MODEL].is_array());
    }
}
