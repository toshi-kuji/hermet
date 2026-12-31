//! Administrator-only operations. This is a sample, so it is not real authentication (D10).
//!
//! The administrator name is not in the code; it is passed at deploy time in the variable `ADMIN_NAME` (a secret).
//! Only someone who knows the name can become the administrator, by entering it in the sample login.
//! Without the variable, the admin entry point itself returns 404 (fail closed).
//!
//! The name is used only to recognise the administrator at login (`src/api/auth.rs`). The administrator's user ID is
//! [`ADMIN_ID`], a fixed value a login name cannot take (2026-11-28, review). Before, the user ID was the name itself, so
//! the secret was written as is into the session in KV and into `cart_items` and `recent_views`, tables of the database
//! the pages also read: whoever read such a row could log in as the administrator.

use hermet::{context, Deps, FormData, LocalUrl, Purge, Redirect, Reject, Url, User};

/// The administrator's user ID. `@` is not allowed in a login name (`session::valid_name`), so no visitor's name is this ID.
pub const ADMIN_ID: &str = "@admin";

/// Same format as sample user names (session.rs). Names that are too short could be guessed, so they are not used.
pub fn admin_name(deps: &Deps) -> Option<String> {
    let name = deps.bindings().secret("ADMIN_NAME").ok()?;
    (name.len() >= 16 && crate::session::valid_name(&name)).then_some(name)
}

/// `POST /admin/purge` (scope=product with product_id, catalog, offers-page, offers) → purges the Shared Renderer cache and returns to that page.
/// scope=revoke with user → revokes all of that user's sessions.
pub async fn purge(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let Some(secret_name) = admin_name(&ctx) else {
        return Err(Reject::NotFound);
    };
    if ctx.session().map(|s| s.user.id.as_str()) != Some(ADMIN_ID) {
        return Err(Reject::Login);
    }
    // Revoke all of that user's sessions (the member type changed, the contract ended, and so on; plan 7.3, D37).
    // `user` is a user ID: a visitor's name, or `@admin` for the administrator's own sessions (the administrator's ID
    // is not the secret name, and not a name `valid_name` accepts).
    // The secret name itself is refused: no session has it as its user ID, so revoking it would end nothing while
    // answering "revoked", and it would store a marker under an unkeyed hash of the name for 400 days (the name is
    // meant to be written nowhere)
    if form.get("scope") == Some("revoke") {
        let user = form
            .get("user")
            .filter(|u| *u == ADMIN_ID || (*u != secret_name && crate::session::valid_name(u)))
            .ok_or(Reject::BadRequest)?;
        ctx.sessions()
            .revoke_user(&User {
                id: user.to_string(),
            })
            .await?;
        return Ok(Redirect::to(
            LocalUrl::new("/about?revoked=1").ok_or(Reject::BadRequest)?,
        ));
    }
    let id = form.get("product_id").unwrap_or("1");
    let product = Url::local(&format!("/products/{id}")).ok_or(Reject::BadRequest)?;
    let offers = Url::local("/offers").ok_or(Reject::BadRequest)?;
    let (target, back) = match form.get("scope") {
        // Only that product's page (purged by its path tag so it does not match as a prefix)
        Some("product") => (Purge::Page(product.clone()), product),
        // All product pages
        Some("catalog") => (Purge::Tag("catalog".to_string()), product),
        // Purge the per-member-type Shared Renderers (/offers) by URL, to check that every member type's entry is purged (plan V13)
        Some("offers-page") => (Purge::Page(offers.clone()), offers),
        // The same, purged by tag
        Some("offers") => (Purge::Tag("offers".to_string()), offers),
        _ => return Err(Reject::BadRequest),
    };
    // Purge is rate limited (5 per minute, with a bucket of 25; plan 7.4).
    // A purge refused by the limit is not an error; the outcome is reported in the redirect query (it is queued and the scheduled job purges it later)
    let note = match ctx.purge(&[target]).await? {
        hermet::PurgeOutcome::Done => "done",
        hermet::PurgeOutcome::RateLimited(_) => "limited",
        hermet::PurgeOutcome::Skipped => "skipped",
        hermet::PurgeOutcome::Queued => "queued",
    };
    Ok(Redirect::to(
        LocalUrl::new(&format!("{}?purge={note}", back.as_str())).ok_or(Reject::BadRequest)?,
    ))
}
