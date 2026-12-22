//! What runs outside the Shared Renderer: two forms, two APIs, the Server Island's probe, and the scheduled job.

use hermet::{ApiBody, Bindings, CronDeps, Deps, FormData, InvalidPage, Json, LocalUrl, Purge, Redirect, Reject, Session, Shared, Url};
use serde::Serialize;

use crate::bindings::{NOTICES, OTHER};

/// What code in the Gate gets from the shared-data KV: `direct` through `Bindings::kv` (allowed since 2026-11-28: a KV the
/// Shared Renderer reads is the site's to use; before, it was refused), `shared` through `Shared::kv_text` (must be the value of
/// the key `text`).
#[derive(Serialize)]
pub struct Probe {
    pub direct: String,
    pub shared: String,
}

pub async fn probe(bindings: &Bindings, shared: &Shared) -> Probe {
    let direct = match bindings.kv(NOTICES) {
        Ok(_) => "allowed".to_string(),
        Err(e) => format!("refused: {e}"),
    };
    let shared = match shared.kv_text(NOTICES, "text").await {
        Ok(Some(text)) => text,
        Ok(None) => "NONE".to_string(),
        Err(e) => format!("error: {e}"),
    };
    Probe { direct, shared }
}

/// `POST /api/probe` → the probe as JSON.
pub async fn api(deps: Deps, _session: Option<Session>, _body: ApiBody) -> Result<Json<Probe>, Reject> {
    Ok(Json::new(probe(deps.bindings(), &deps.shared()).await))
}

/// `POST /form/probe` → redirects to /form-done with the probe in the query (letters, digits and `-` only).
pub async fn form(deps: Deps, _session: Option<Session>, _form: FormData) -> Result<Redirect, Reject> {
    let p = probe(deps.bindings(), &deps.shared()).await;
    let plain = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
    let direct = if p.direct.starts_with("refused: ") { "refused" } else { "allowed" };
    Ok(Redirect::to(LocalUrl::new(&format!("/form-done?direct={direct}&shared={}", plain(&p.shared))).ok_or(Reject::BadRequest)?))
}

/// `POST /login`, and `POST /session` (the same form at a path with no page) → without a name the input is not accepted:
/// the login page is shown again (422), with its Server Island.
/// With one, a redirect to /form-done. No session is started: the check is about the page shown again.
pub async fn login(_deps: Deps, _session: Option<Session>, form: FormData) -> Result<Redirect, Reject> {
    if form.get("name").unwrap_or_default().trim().is_empty() {
        return Err(Reject::Invalid(InvalidPage::of(&crate::pages::login::Login)));
    }
    Ok(Redirect::to(LocalUrl::new("/form-done").ok_or(Reject::BadRequest)?))
}

#[derive(Serialize)]
pub struct Purged {
    outcome: String,
}

/// `POST /api/purge` → purges the page of the key `text` and returns the outcome (Done on hermet dev, whose stand-in removes the page; Skipped in local wrangler dev).
pub async fn purge(deps: Deps, _session: Option<Session>, _body: ApiBody) -> Result<Json<Purged>, Reject> {
    let page = Url::local("/kv/text/text").ok_or(Reject::BadRequest)?;
    let outcome = deps.purge(&[Purge::Page(page)]).await?;
    Ok(Json::new(Purged { outcome: format!("{outcome:?}") }))
}

/// The scheduled job: writes the key `text`, and a report of what it could reach (the key `cron-report`).
pub async fn cron(deps: CronDeps) -> hermet::Result<()> {
    let kv = deps.shared_kv(NOTICES)?;
    let err = |e: worker::kv::KvError| worker::Error::RustError(e.to_string());
    kv.put("text", "written by the scheduled job").map_err(err)?.execute().await.map_err(err)?;
    // A KV that is not declared as shared data is not handed out as one; the shared one is also an ordinary binding
    let undeclared = if deps.shared_kv(OTHER).is_err() { "refused" } else { "allowed" };
    let direct = if deps.bindings().kv(NOTICES).is_err() { "refused" } else { "allowed" };
    let other = if deps.bindings().kv(OTHER).is_ok() { "allowed" } else { "refused" };
    kv.put("cron-report", format!("shared_kv(OTHER)={undeclared} bindings.kv(NOTICES)={direct} bindings.kv(OTHER)={other}")).map_err(err)?.execute().await.map_err(err)?;
    Ok(())
}
