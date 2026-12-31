//! Webhook example (plan 12.1, D33): an outside service (payments etc.) notifies us that a subscription changed.
//! Not connected to a real payment provider. The signature format is the same as Stripe's (`Stripe-Signature: t=…,v1=…`).
//! Instead of a payment provider, the `provider_subscriptions` table is the "place to re-fetch the current state from" (set via `/webhooks/provider`, also signed).
//!
//! How it is written (the same pattern as Webhook in the README):
//!  1. Treat an event as a signal that "this subscription changed"; do not use the state in its payload
//!  2. **One at a time per subscription**: keep a per-subscription "in progress" lock in D1 (a random token with an expiry). If it cannot be taken, return 429 and wait for a retry.
//!     After taking it, check again whether the event was already processed (it may have been processed while we waited for the lock)
//!  3. Re-fetch the subscription's current state from the sender
//!  4. Commit the event record, the update of the **per-subscription state**, and the lock removal in the same D1 batch. Each is conditional on "the token is still ours"
//!  5. **Entitlements are decided at read time from the user's active subscriptions** (`plan`). With one row per user, when a resubscription
//!     changes the subscription ID, a late cancellation of the old subscription removes the new subscription's entitlement (fixed on 2026-11-20 after review feedback)
use hermet::{context, Reject, WebhookBody};
use serde::{Deserialize, Serialize};
use worker::{D1Database, Delay};

use super::favorites::DB;

/// Secret name of the signing secret (`hermet secret put DEMO_WEBHOOK_SECRET` in production; `.dev.vars` locally).
pub const SECRET: &str = "DEMO_WEBHOOK_SECRET";
/// For checks: a name registered only in `.or()` (/webhooks/or-only). Its value is given only to the Worker for local tests,
/// in `.dev.vars` for `hermet dev --mode local-checks` (never set in production; tests/webhook-or-only.cjs)
pub const OR_ONLY: &str = "DEMO_OR_ONLY";
/// For checks: a variable registered nowhere (control). Its value is given only to the Worker for local tests
pub const PLAIN: &str = "DEMO_PLAIN_VAR";

/// Expiry of the "in progress" lock (milliseconds). In real code, make it longer than the timeout for querying the sender (30 seconds, for example).
/// This example keeps it short so that writes after expiry can be checked.
const LEASE_MS: f64 = 5_000.0;
/// Upper bound for the test-only wait after fetching the current state (milliseconds; widens the gap between fetching and writing to cause an interleaving)
const MAX_DELAY_MS: u64 = 8_000;

/// Event: this subscription changed.
#[derive(Deserialize)]
struct Event {
    id: String,
    subscription: String,
    /// Tests only: how long to wait after fetching the current state
    #[serde(default)]
    delay_ms: u64,
}

#[derive(Deserialize)]
struct Seen {
    #[allow(dead_code)]
    id: String,
}

/// The sender's current state of the subscription.
#[derive(Deserialize)]
struct Current {
    user_id: String,
    status: String,
}

#[derive(Serialize, Deserialize)]
pub struct Plan {
    plan: String,
}

fn short(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max
}

fn valid(e: &Event) -> bool {
    short(&e.id, 100) && short(&e.subscription, 100) && e.delay_ms <= MAX_DELAY_MS
}

async fn seen(db: &D1Database, id: &str) -> Result<bool, Reject> {
    Ok(db
        .prepare("SELECT id FROM webhook_events WHERE id = ?1")
        .bind(&[id.into()])?
        .first::<Seen>(None)
        .await?
        .is_some())
}

/// Re-fetches the subscription's current state from the sender (the fake payment provider). 400 for unknown subscriptions.
async fn current(db: &D1Database, subscription: &str) -> Result<Current, Reject> {
    db.prepare("SELECT user_id, status FROM provider_subscriptions WHERE subscription_id = ?1")
        .bind(&[subscription.into()])?
        .first(None)
        .await?
        .ok_or(Reject::BadRequest)
}

fn token() -> String {
    let r = || (worker::js_sys::Math::random() * u64::MAX as f64) as u64;
    format!("{:016x}{:016x}", r(), r())
}

/// Takes the per-subscription "in progress" lock. Returns the token if it was taken.
async fn lock(db: &D1Database, key: &str) -> Result<Option<String>, Reject> {
    let mine = token();
    let now = worker::Date::now().as_millis() as f64;
    let took = db
        .prepare(
            "INSERT INTO webhook_locks (key, token, until) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET token = excluded.token, until = excluded.until WHERE webhook_locks.until < ?4",
        )
        .bind(&[key.into(), mine.as_str().into(), (now + LEASE_MS).into(), now.into()])?
        .run()
        .await?
        .meta()?
        .and_then(|m| m.changes)
        .unwrap_or(0);
    Ok((took == 1).then_some(mine))
}

async fn unlock(db: &D1Database, key: &str, mine: &str) -> Result<(), Reject> {
    db.prepare("DELETE FROM webhook_locks WHERE key = ?1 AND token = ?2")
        .bind(&[key.into(), mine.into()])?
        .run()
        .await?;
    Ok(())
}

/// Token check (?1 is the lock key, ?2 is our token).
const HELD: &str = "EXISTS (SELECT 1 FROM webhook_locks WHERE key = ?1 AND token = ?2)";

/// `POST /webhooks/demo`: a signal that this subscription changed. One at a time per subscription; state is written per subscription.
pub async fn subscription_changed(ctx: context::Webhook, body: WebhookBody) -> Result<(), Reject> {
    let e: Event = body.json()?;
    if !valid(&e) {
        return Err(Reject::BadRequest);
    }
    let db = ctx.bindings().d1(DB)?;
    if seen(&db, &e.id).await? {
        return Ok(()); // Already processed. With 200, the sender stops retrying
    }
    // 1. One at a time per subscription
    let key = format!("sub:{}", e.subscription);
    let Some(mine) = lock(&db, &key).await? else {
        return Err(Reject::TooManyRequests); // 429: the same subscription is being processed. The sender retries later
    };
    // The same event may have been processed while we waited for the lock
    if seen(&db, &e.id).await? {
        unlock(&db, &key, &mine).await?;
        return Ok(());
    }
    // 2. Re-fetch the subscription's current state from the sender
    let now = current(&db, &e.subscription).await;
    let now = match now {
        Ok(now) => now,
        Err(r) => {
            unlock(&db, &key, &mine).await?;
            return Err(r);
        }
    };
    if e.delay_ms > 0 {
        Delay::from(std::time::Duration::from_millis(e.delay_ms)).await;
    }
    // 3. If the token is still ours, commit the event record, the per-subscription state update, and the lock removal in one transaction
    let at = worker::Date::now().as_millis() as f64;
    let results = db
        .batch(vec![
            db.prepare(format!("INSERT INTO webhook_events (id, received_at) SELECT ?3, ?4 WHERE {HELD}"))
                .bind(&[key.as_str().into(), mine.as_str().into(), e.id.as_str().into(), at.into()])?,
            db.prepare(format!(
                "INSERT INTO subscriptions (subscription_id, user_id, status, updated_at) SELECT ?3, ?4, ?5, ?6 WHERE {HELD} \
                 ON CONFLICT(subscription_id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at"
            ))
            .bind(&[key.as_str().into(), mine.as_str().into(), e.subscription.as_str().into(), now.user_id.as_str().into(), now.status.as_str().into(), at.into()])?,
            db.prepare("DELETE FROM webhook_locks WHERE key = ?1 AND token = ?2").bind(&[key.as_str().into(), mine.as_str().into()])?,
        ])
        .await?;
    if results
        .first()
        .and_then(|r| r.meta().ok().flatten())
        .and_then(|m| m.changes)
        != Some(1)
    {
        // The lock expired and another run took it. Nothing was written, so the retry re-fetches the current state
        return Err(Reject::TooManyRequests);
    }
    Ok(())
}

/// Entry point for checks only (tests/webhook.cjs): `POST /webhooks/check-unlocked`. A version that does not process one at a time.
/// It exists to reproduce stale state left behind when another run interleaves between re-fetching and writing. Do not copy it.
pub async fn subscription_changed_unlocked(
    ctx: context::Webhook,
    body: WebhookBody,
) -> Result<(), Reject> {
    let e: Event = body.json()?;
    if !valid(&e) {
        return Err(Reject::BadRequest);
    }
    let db = ctx.bindings().d1(DB)?;
    if seen(&db, &e.id).await? {
        return Ok(());
    }
    let now = current(&db, &e.subscription).await?;
    if e.delay_ms > 0 {
        Delay::from(std::time::Duration::from_millis(e.delay_ms)).await;
    }
    let at = worker::Date::now().as_millis() as f64;
    db.batch(vec![
        db.prepare("INSERT INTO webhook_events (id, received_at) VALUES (?1, ?2)").bind(&[e.id.as_str().into(), at.into()])?,
        db.prepare(
            "INSERT INTO subscriptions (subscription_id, user_id, status, updated_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(subscription_id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at",
        )
        .bind(&[e.subscription.as_str().into(), now.user_id.as_str().into(), now.status.as_str().into(), at.into()])?,
    ])
    .await?;
    Ok(())
}

/// Entry point for checks only (tests/webhook.cjs): `POST /webhooks/check-per-user`. Processes one at a time, but writes the state
/// as one row per user (the pattern of the earlier README). It exists to reproduce how, when a resubscription changes the subscription ID,
/// a late cancellation of the old subscription removes the new subscription's entitlement. Do not copy it. Read the result with `GET /api/plan?view=per-user`.
pub async fn subscription_changed_per_user(
    ctx: context::Webhook,
    body: WebhookBody,
) -> Result<(), Reject> {
    let e: Event = body.json()?;
    if !valid(&e) {
        return Err(Reject::BadRequest);
    }
    let db = ctx.bindings().d1(DB)?;
    if seen(&db, &e.id).await? {
        return Ok(());
    }
    let key = format!("sub:{}", e.subscription);
    let Some(mine) = lock(&db, &key).await? else {
        return Err(Reject::TooManyRequests);
    };
    let now = current(&db, &e.subscription).await?;
    let plan = if now.status == "active" {
        "paid"
    } else {
        "free"
    };
    let at = worker::Date::now().as_millis() as f64;
    db.batch(vec![
        db.prepare(format!("INSERT INTO webhook_events (id, received_at) SELECT ?3, ?4 WHERE {HELD}"))
            .bind(&[key.as_str().into(), mine.as_str().into(), e.id.as_str().into(), at.into()])?,
        db.prepare(format!(
            "INSERT INTO plans (user_id, plan, event_created) SELECT ?3, ?4, ?5 WHERE {HELD} \
             ON CONFLICT(user_id) DO UPDATE SET plan = excluded.plan, event_created = excluded.event_created"
        ))
        .bind(&[key.as_str().into(), mine.as_str().into(), now.user_id.as_str().into(), plan.into(), at.into()])?,
        db.prepare("DELETE FROM webhook_locks WHERE key = ?1 AND token = ?2").bind(&[key.as_str().into(), mine.as_str().into()])?,
    ])
    .await?;
    Ok(())
}

#[derive(Deserialize)]
struct ProviderUpdate {
    subscription: String,
    user: String,
    status: String,
}

/// `POST /webhooks/provider`: sets the current state of a subscription at the fake payment provider (tests use it to subscribe, cancel and resubscribe; signed).
pub async fn provider_set(ctx: context::Webhook, body: WebhookBody) -> Result<(), Reject> {
    let u: ProviderUpdate = body.json()?;
    if !short(&u.subscription, 100)
        || !short(&u.user, 64)
        || !matches!(u.status.as_str(), "active" | "canceled")
    {
        return Err(Reject::BadRequest);
    }
    ctx.bindings()
        .d1(DB)?
        .prepare("INSERT INTO provider_subscriptions (subscription_id, user_id, status) VALUES (?1, ?2, ?3) ON CONFLICT(subscription_id) DO UPDATE SET status = excluded.status")
        .bind(&[u.subscription.as_str().into(), u.user.as_str().into(), u.status.as_str().into()])?
        .run()
        .await?;
    Ok(())
}

#[derive(Deserialize)]
struct Active {
    active: u32,
}

/// Answer of `GET /checks/webhook-secret`. Returns no values, only whether they could be read.
#[derive(Serialize)]
pub struct SecretCheck {
    secret: bool,
    var: bool,
    /// Whether a name registered only in `.or()` could be read (as either secret or var)
    or_only: bool,
    /// Whether a variable registered nowhere could be read (control; true in the test Worker)
    plain: bool,
}

/// `GET /checks/webhook-secret`: for checks (tests/api-get.cjs). Tries to read the webhook signing secret (set in production) from a normal
/// handler's `Bindings`. Hermet refuses, so both are false (no values are returned).
pub async fn webhook_secret_check(ctx: context::ApiGet) -> Result<SecretCheck, Reject> {
    let b = ctx.bindings();
    let readable = |name: &str| b.secret(name).is_ok() || b.var(name).is_ok();
    Ok(SecretCheck {
        secret: b.secret(SECRET).is_ok(),
        var: b.var(SECRET).is_ok(),
        or_only: readable(OR_ONLY),
        plain: readable(PLAIN),
    })
}

/// `POST /webhooks/or-only`: for checks. Returns 200 doing nothing once the signature passes. A signature passing with the secret registered only in `.or()`
/// confirms that the test Worker really has that value (tests/webhook-or-only.cjs).
#[cfg(feature = "local-checks")]
pub async fn noop(_ctx: context::Webhook, _body: WebhookBody) -> Result<(), Reject> {
    Ok(())
}

/// `GET /api/plan`: the logged-in user's current entitlement. **paid if there is at least one active subscription** (decided at read time from the per-subscription state).
/// `?view=per-user` returns, for comparison, the result of the one-row-per-user pattern (/webhooks/check-per-user).
pub async fn plan(ctx: context::ApiGet) -> Result<Plan, Reject> {
    let s = ctx.session().ok_or(Reject::Login)?;
    let db = ctx.bindings().d1(DB)?;
    if ctx.query().get("view") == Some("per-user") {
        let row: Option<Plan> = db
            .prepare("SELECT plan FROM plans WHERE user_id = ?1")
            .bind(&[s.user.id.as_str().into()])?
            .first(None)
            .await?;
        return Ok(row.unwrap_or(Plan {
            plan: "free".to_string(),
        }));
    }
    let row: Option<Active> = db
        .prepare("SELECT EXISTS (SELECT 1 FROM subscriptions WHERE user_id = ?1 AND status = 'active') AS active")
        .bind(&[s.user.id.as_str().into()])?
        .first(None)
        .await?;
    let paid = row.is_some_and(|r| r.active == 1);
    Ok(Plan {
        plan: if paid { "paid" } else { "free" }.to_string(),
    })
}
