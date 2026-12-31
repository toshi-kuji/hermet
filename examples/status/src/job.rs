//! The weekly job. It is the only code in the Worker that writes shared data: no request from a user reaches it.

use hermet::{context, Result, PURGE_QUEUE_TABLE};
use worker::{wasm_bindgen::JsValue, Error, Fetch, Headers, Method, Request, RequestInit};

use crate::bindings::{NOTICES, STATUS_DB};
use crate::manifest::STATUS_TAG;
use crate::source::{snapshot, Summary, KEPT, SUMMARY_URL};

/// Reads Cloudflare's status summary and keeps a snapshot of it:
///
/// - D1, in one batch (a transaction): the snapshot in the slot of the next run number (run % 10, so the eleventh run
///   overwrites the oldest), its services' states in place of that slot's old ones, and a purge of `/status` in the purge
///   queue. The purge is in the same batch so that the cached page follows D1 whatever happens next: `hermet::scheduled`
///   processes the queue after this job, even when the job then fails. `/status/live` needs none (Cache::None).
/// - KV, after that: the open incidents that touch a shown service (JSON, key `incidents`). Explanatory text: if this
///   write fails, the job reports the error and the pages show the new states with last week's texts.
///
/// If the summary cannot be read, nothing is written and the job fails (the last snapshot stays on the page).
pub async fn take_snapshot(ctx: context::Cron) -> Result<()> {
    let headers = Headers::new();
    headers.set("accept", "application/json")?;
    headers.set("user-agent", "hermet-status-demo (weekly)")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let mut res = Fetch::Request(Request::new_with_init(SUMMARY_URL, &init)?)
        .send()
        .await?;
    if res.status_code() != 200 {
        return Err(Error::RustError(format!(
            "status summary: HTTP {}",
            res.status_code()
        )));
    }
    let summary: Summary = serde_json::from_str(&res.text().await?)
        .map_err(|e| Error::RustError(format!("status summary: {e}")))?;
    let snap = snapshot(summary);

    let db = ctx.shared_d1(STATUS_DB)?;
    // The next run number and its slot, computed in SQL so the batch below is the only place they are decided
    let next = "(SELECT coalesce(max(run), 0) + 1 FROM snapshots)";
    let mut batch = vec![db
        .prepare(format!(
            "INSERT OR REPLACE INTO snapshots (slot, run, taken_at, source_updated_at, indicator, description) \
             VALUES ({next} % {KEPT}, {next}, strftime('%Y-%m-%d %H:%M', 'now'), ?1, ?2, ?3)"
        ))
        .bind(&[snap.source_updated_at.as_str().into(), snap.indicator.as_str().into(), snap.description.as_str().into()])?];
    let latest = "(SELECT slot FROM snapshots ORDER BY run DESC LIMIT 1)";
    batch.push(db.prepare(format!(
        "DELETE FROM snapshot_services WHERE slot = {latest}"
    )));
    for (position, (name, status)) in snap.services.iter().enumerate() {
        batch.push(
            db.prepare(format!("INSERT INTO snapshot_services (slot, position, name, status) VALUES ({latest}, ?1, ?2, ?3)"))
                .bind(&[JsValue::from(position as u32), (*name).into(), status.as_str().into()])?,
        );
    }
    // The purge queue row (kind tag, value status), the form external tools use too (App::purge_queue)
    batch.push(
        db.prepare(format!(
            "INSERT INTO {PURGE_QUEUE_TABLE} (kind, value) VALUES ('tag', ?1)"
        ))
        .bind(&[STATUS_TAG.into()])?,
    );
    db.batch(batch).await?;

    let text =
        serde_json::to_string(&snap.incidents).map_err(|e| Error::RustError(e.to_string()))?;
    let kv_err = |e: worker::kv::KvError| Error::RustError(e.to_string());
    ctx.shared_kv(NOTICES)?
        .put("incidents", text)
        .map_err(kv_err)?
        .execute()
        .await
        .map_err(kv_err)
}
