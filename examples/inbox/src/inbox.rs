//! The handler of incoming email, and the consumer that works on a message once it is stored.
//!
//! The handler does what has to be done before the sender's server gets its answer: it keeps the message. The rest runs
//! in the consumer, which Cloudflare can call again when it fails.
//!
//! The same message can arrive more than once: Cloudflare or the sender's server may send it again after a failure, and
//! also after it was accepted. So the row is made first, and its number is the key in R2 and what the queue carries: a
//! second run finds the row and writes the same things again, or has nothing left to do.
use serde::{Deserialize, Serialize};

/// The one address this site takes email for
pub const ADDRESS: &str = "inbox@example.com";

/// What the queue carries: the number of the message's row. Its messages hold 128 KB, and an email can have 25 MiB
#[derive(Serialize, Deserialize)]
pub struct Stored {
    pub id: u32,
}

/// Where a message is in R2
pub fn key(id: u32) -> String {
    format!("messages/{id}.eml")
}

/// What the page says for a state
pub fn state_label(state: &str) -> &'static str {
    match state {
        "arriving" => "Arriving",
        "stored" => "Stored",
        "read" => "Read",
        _ => "Unknown",
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
struct Row {
    id: u32,
    state: String,
}

/// Every message that Cloudflare delivers to this Worker.
///
/// `Ok(())` accepts it, or, after `set_reject`, rejects it for good. An `Err` (each `?` here) is a temporary failure:
/// the sender's server may send the message again.
#[cfg(target_arch = "wasm32")]
pub async fn receive(
    ctx: hermet::context::IncomingEmail,
    message: worker::ForwardableEmailMessage,
) -> Result<(), hermet::Retry> {
    use crate::bindings::{ARRIVED, BRAKE, DB, MAIL};
    use worker::wasm_bindgen::JsValue;
    if !message.to().eq_ignore_ascii_case(ADDRESS) {
        message.set_reject("There is no such address here");
        return Ok(());
    }
    // Anyone can write any sender on an email. It is good for a brake, and proves nothing
    ctx.limit(BRAKE, &message.from()).await?;

    let db = ctx.bindings().d1(DB)?;
    // A message without a Message-ID cannot be told from another one: it is a new row each time it arrives
    let message_id = worker::Headers(message.headers())
        .get("message-id")?
        .map_or(JsValue::NULL, JsValue::from);
    // The size can differ from one delivery to the next (servers on the way add headers): it is the one of the bytes that
    // go to R2 below, so a message that is stored keeps its own
    let row: Row = db
        .prepare(
            "INSERT INTO messages (recipient, sender, message_id, size) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (recipient, sender, message_id)
             DO UPDATE SET size = CASE state WHEN 'arriving' THEN excluded.size ELSE size END
             RETURNING id, state",
        )
        .bind(&[
            ADDRESS.into(),
            message.from().into(),
            message_id,
            message.raw_size().into(),
        ])?
        .first(None)
        .await?
        .ok_or_else(|| hermet::Retry::because("the row of the message did not come back"))?;
    if row.state != "arriving" {
        // It was here before, and nothing is left to do
        return Ok(());
    }
    // The stream goes to R2 as it arrives, so the Worker never holds the whole message. R2 has to know its length
    let raw = worker::FixedLengthStream::wrap(message.raw_byte_stream(), message.raw_size() as u64);
    ctx.bindings()
        .r2(MAIL)?
        .put(key(row.id), raw)
        .execute()
        .await?;
    ctx.queue(ARRIVED)?.send(&Stored { id: row.id }).await?;
    // Last: a message that failed before this line is stored and sent to the queue once more when it comes again.
    // The consumer may have been faster
    db.prepare("UPDATE messages SET state = 'stored' WHERE id = ?1 AND state = 'arriving'")
        .bind(&[row.id.into()])?
        .run()
        .await?;
    Ok(())
}

/// The consumer of the queue: the place for the slow work on a message (reading its text, telling someone). This sample
/// only looks that it is there, and marks it as read. A second run for the same message changes nothing.
#[cfg(target_arch = "wasm32")]
pub async fn read(ctx: hermet::context::Queue, stored: Stored) -> Result<(), hermet::Retry> {
    use crate::bindings::{DB, MAIL};
    if ctx
        .bindings()
        .r2(MAIL)?
        .head(key(stored.id))
        .await?
        .is_none()
    {
        return Err(hermet::Retry::because(format!(
            "{} is not in R2",
            key(stored.id)
        )));
    }
    ctx.bindings()
        .d1(DB)?
        .prepare("UPDATE messages SET state = 'read' WHERE id = ?1")
        .bind(&[stored.id.into()])?
        .run()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_of_the_table_has_its_label() {
        assert_eq!(
            (
                state_label("arriving"),
                state_label("stored"),
                state_label("read")
            ),
            ("Arriving", "Stored", "Read")
        );
        assert_eq!(state_label("other"), "Unknown");
    }
}
