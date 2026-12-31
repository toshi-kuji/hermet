//! The jobs: the message the queue carries, the form's choices, the form's handler and the two consumers.
//!
//! A job is one row of the table `jobs` (db/migrations/LOG). The form adds the rows and sends one message per row,
//! holding the row's number and nothing else: the row is where the job's state is, and the message only says which
//! row to work on. Cloudflare delivers a message at least once, so a consumer can be called twice for one job; here
//! that sets the same state twice, which changes nothing.
use serde::{Deserialize, Serialize};

/// How many jobs the table keeps (the page shows them all)
pub const KEPT: u32 = 20;

/// A message: the number of the job's row. Sent as JSON (`{"id":7}`), read back as this type by the consumers.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Job {
    pub id: u32,
}

/// The two kinds of job, as the column `kind` holds them
pub const SUCCEEDS: &str = "succeeds";
pub const FAILS: &str = "fails";

/// The kinds of job a choice of the form stands for (the value of the radio button `jobs`). `None` for a value the
/// form does not have.
pub fn chosen(choice: &str) -> Option<&'static [&'static str]> {
    match choice {
        "both" => Some(&[SUCCEEDS, FAILS]),
        "succeeds" => Some(&[SUCCEEDS]),
        "fails" => Some(&[FAILS]),
        _ => None,
    }
}

/// What the page says for a state
pub fn state_label(state: &str) -> &'static str {
    match state {
        "queued" => "Queued",
        "done" => "Done",
        "given up" => "Given up",
        _ => "Unknown",
    }
}

/// `POST /`: adds one row per chosen job, sends the rows' numbers to the queue in one batch, and sends the browser
/// back to the page (303). The response does not wait for the jobs: the consumer runs them afterwards.
///
/// The rows are added before the messages are sent. If the send fails, the answer is 500 and the rows stay "queued":
/// nothing will run them, and the page shows that.
#[cfg(target_arch = "wasm32")]
pub async fn enqueue(
    ctx: hermet::context::Form,
    form: hermet::FormData,
) -> Result<hermet::Redirect, hermet::Reject> {
    use crate::bindings::{JOBS, LOG};
    let kinds = chosen(form.get("jobs").unwrap_or_default()).ok_or(hermet::Reject::BadRequest)?;
    let db = ctx.bindings().d1(LOG)?;
    let mut statements = Vec::new();
    for kind in kinds {
        statements.push(
            db.prepare("INSERT INTO jobs (kind) VALUES (?1) RETURNING id")
                .bind(&[(*kind).into()])?,
        );
    }
    // The table keeps the latest KEPT jobs
    statements.push(
        db.prepare("DELETE FROM jobs WHERE id <= (SELECT MAX(id) FROM jobs) - ?1")
            .bind(&[KEPT.into()])?,
    );
    let results = db.batch(statements).await?;
    let mut jobs = Vec::new();
    for result in results.iter().take(kinds.len()) {
        jobs.extend(result.results::<Job>()?);
    }
    ctx.queue(JOBS)?.send_batch(jobs).await?;
    Ok(hermet::Redirect::to(
        hermet::LocalUrl::new("/").ok_or(hermet::Reject::BadRequest)?,
    ))
}

#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
struct Kind {
    kind: String,
}

/// The consumer of the jobs' queue (`RUN`): counts the delivery, then finishes the job, or fails when the job is of
/// the kind that fails. `Err` has Cloudflare deliver the message again; after the consumer's retries are used up, the
/// message moves to the dead letter queue, where `give_up` receives it.
#[cfg(target_arch = "wasm32")]
pub async fn run(ctx: hermet::context::Queue, job: Job) -> Result<(), hermet::Retry> {
    let db = ctx.bindings().d1(crate::bindings::LOG)?;
    // The count is for the page: it shows how many times the queue delivered the job
    let row: Option<Kind> = db
        .prepare("UPDATE jobs SET deliveries = deliveries + 1 WHERE id = ?1 RETURNING kind")
        .bind(&[job.id.into()])?
        .first(None)
        .await?;
    match row {
        // The row is gone (the table keeps the latest 20): nothing is left to do, and a retry would not bring it back
        None => Ok(()),
        Some(row) if row.kind == FAILS => Err(hermet::Retry::because(format!(
            "job {} is of the kind that fails",
            job.id
        ))),
        Some(_) => {
            db.prepare("UPDATE jobs SET state = 'done' WHERE id = ?1")
                .bind(&[job.id.into()])?
                .run()
                .await?;
            Ok(())
        }
    }
}

/// The consumer of the dead letter queue (`GIVEN_UP`): marks the job as given up.
#[cfg(target_arch = "wasm32")]
pub async fn give_up(ctx: hermet::context::Queue, job: Job) -> Result<(), hermet::Retry> {
    let db = ctx.bindings().d1(crate::bindings::LOG)?;
    db.prepare("UPDATE jobs SET state = 'given up' WHERE id = ?1")
        .bind(&[job.id.into()])?
        .run()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_of_the_form_stands_for_its_jobs() {
        assert_eq!(chosen("both"), Some(&[SUCCEEDS, FAILS][..]));
        assert_eq!(chosen("succeeds"), Some(&[SUCCEEDS][..]));
        assert_eq!(chosen("fails"), Some(&[FAILS][..]));
        // A value the form does not have, or none
        assert_eq!(chosen("all"), None);
        assert_eq!(chosen(""), None);
    }

    /// The choices here are the values of the form's radio buttons, and the form has no other
    #[test]
    fn the_choices_are_the_forms_radio_buttons() {
        let html = include_str!("pages/home.html");
        let values: Vec<&str> = html
            .split("name=\"jobs\" value=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        assert_eq!(values, ["both", "succeeds", "fails"]);
        assert!(values.iter().all(|v| chosen(v).is_some()));
    }

    #[test]
    fn every_state_of_the_table_has_its_label() {
        assert_eq!(
            (
                state_label("queued"),
                state_label("done"),
                state_label("given up")
            ),
            ("Queued", "Done", "Given up")
        );
        assert_eq!(state_label("other"), "Unknown");
    }
}
