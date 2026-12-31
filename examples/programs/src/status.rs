//! One token for every caller, in the secret STATUS_TOKEN. Hermet compares it: nothing here reads it.

use hermet::{context, Answer, ApiBody, Reject};

pub async fn status(ctx: context::ProgramApi, _body: ApiBody) -> Result<Answer, Reject> {
    let jobs = ctx
        .bindings()
        .d1(crate::bindings::DB)?
        .prepare("SELECT COUNT(*) AS n FROM jobs")
        .first::<u32>(Some("n"))
        .await?;
    Ok(Answer::json(200, &serde_json::json!({ "jobs": jobs })))
}
