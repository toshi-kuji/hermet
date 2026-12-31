//! A JSON API with a documented error body, for customers who each have a key.

use hermet::{context, Answer, ApiBody, BearerToken, Reject};

use crate::bindings::DB;

/// Who sent the request: what `customer` finds, and `add` reads as `ctx.caller()`.
pub struct Customer {
    id: String,
}

/// The customer whose key it is. The table holds the hash of each key.
pub async fn customer(
    ctx: context::CallerCheck,
    key: BearerToken,
) -> Result<Option<Customer>, Reject> {
    let find = ctx
        .bindings()
        .d1(DB)?
        .prepare("SELECT customer FROM api_keys WHERE hash = ?1")
        .bind(&[key.sha256().into()])?;
    Ok(find
        .first::<String>(Some("customer"))
        .await?
        .map(|id| Customer { id }))
}

#[derive(serde::Deserialize)]
struct Job {
    text: String,
}

/// Every error of this API: `{"error":{"code":"…","message":"…"}}`
fn problem(status: u16, code: &str, message: &str) -> Answer {
    Answer::json(
        status,
        &serde_json::json!({ "error": { "code": code, "message": message } }),
    )
}

/// Takes a job and answers 202 without a body. The same job sent again under its key is 202 too, and is stored once.
pub async fn add(ctx: context::ProgramApi<Customer>, body: ApiBody) -> Result<Answer, Reject> {
    let Some(key) = ctx
        .header("idempotency-key")?
        .filter(|k| !k.is_empty() && k.len() <= 100)
    else {
        return Ok(problem(
            400,
            "no_idempotency_key",
            "Send an Idempotency-Key header of 1 to 100 characters.",
        ));
    };
    let Ok(job) = body.json::<Job>() else {
        return Ok(problem(
            400,
            "not_a_job",
            "The body is not a job: {\"text\": \"…\"}.",
        ));
    };
    let (db, customer) = (ctx.bindings().d1(DB)?, ctx.caller().id.as_str());
    db.prepare("INSERT INTO jobs (customer, idempotency_key, text) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING")
        .bind(&[customer.into(), key.into(), job.text.as_str().into()])?
        .run()
        .await?;
    let stored = db
        .prepare("SELECT text FROM jobs WHERE customer = ?1 AND idempotency_key = ?2")
        .bind(&[customer.into(), key.into()])?
        .first::<String>(Some("text"))
        .await?;
    if stored.as_deref() != Some(job.text.as_str()) {
        return Ok(problem(
            409,
            "key_used",
            "This Idempotency-Key was used for another job.",
        ));
    }
    Ok(Answer::empty(202))
}
