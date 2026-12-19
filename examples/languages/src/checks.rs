//! Routes for checks only, in the build of mode local-checks (`tests/local.py`):
//!
//! - an API, a webhook and a WebSocket route. A site that turns its languages on keeps their URLs: none of them gets a
//!   language.
//! - the cache and the purges of a page in languages: a note read from KV, cached in each language
//!   (`/en/checks/notes/1`, `/ja/checks/notes/1`), the same kept across deploys (`/en/checks/kept/1`), and one at its
//!   path only (`/checks/plain/1`). A form and a queue's consumer write a note's text and purge its pages in that
//!   language alone, when one translation changed, or in every language, when a translation was added (with
//!   `Lang::purges`): the cached 404 of a language that had no text goes with them.

use hermet::{
    context, App, Cache, ClosedConnection, Connection, Deps, Form, FormData, GetDeps, LocalUrl, Page, Purge, PurgeOutcome, Query, QueueDeps, Redirect, Reject, Result, Retry, Room, RoomDeps,
    RouteParams, Session, Url, Verify, Webhook, WebhookBody, WebhookDeps, WebSocketRoute,
};
use serde::{Deserialize, Serialize};

use crate::bindings::{NOTES, TRANSLATED};
use crate::lang::Lang;

/// The secret of the webhook's signatures (`.dev.vars` locally)
pub const SECRET: &str = "CHECKS_WEBHOOK_SECRET";

/// The room's route: a message each way is a `String`, and the room says what it heard.
pub const ECHO: WebSocketRoute<String, String, Line> = WebSocketRoute::new("echo");

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Line {
    Hello { room: String },
    Heard { text: String },
}

pub fn routes(app: App<Lang>) -> App<Lang> {
    app.shared_kv(NOTES)
        // One cache policy for every language; one entry per language
        .page(Page::at("/checks/notes/{id}", note).cache(Cache::Ttl(3600)))
        .page(Page::at("/checks/kept/{id}", note).cache(Cache::Ttl(3600)).keep_across_deploys(1))
        .page(Page::at("/checks/plain/{id}", plain).cache(Cache::Ttl(3600)).unlocalized())
        .form(Form::at("/checks/notes", write))
        .consumer(TRANSLATED, translated)
        .api(hermet::Api::get("/checks/api", api))
        .webhook(Webhook::at("/checks/webhook", Verify::stripe(SECRET), webhook))
        .websocket(hermet::websocket_route!(ECHO, "/checks/rooms/{room}/ws", choose).opened(opened).message(message).closed(closed).from_handler(from_handler))
}

#[derive(Serialize)]
pub struct Answer {
    route: &'static str,
    q: Option<String>,
}

async fn api(_deps: GetDeps, _session: Option<Session>, query: Query) -> std::result::Result<Answer, Reject> {
    Ok(Answer { route: "api", q: query.get("q").map(str::to_string) })
}

#[derive(Deserialize)]
struct Event {
    id: String,
}

async fn webhook(_deps: WebhookDeps, body: WebhookBody) -> std::result::Result<(), Reject> {
    let event: Event = body.json()?;
    if event.id.is_empty() {
        return Err(Reject::BadRequest);
    }
    Ok(())
}

async fn choose(_deps: GetDeps, _session: Option<Session>, params: RouteParams) -> std::result::Result<Room, Reject> {
    Ok(Room::named(params.require("room")?))
}

async fn opened(room: RoomDeps<Line>, connection: Connection<Line>) -> Result<()> {
    let _ = room;
    connection.reply(&Line::Hello { room: "echo".to_string() }).await?;
    Ok(())
}

async fn message(_room: RoomDeps<Line>, connection: Connection<Line>, text: String) -> Result<()> {
    connection.reply(&Line::Heard { text }).await?;
    Ok(())
}

async fn closed(_room: RoomDeps<Line>, _connection: ClosedConnection) -> Result<()> {
    Ok(())
}

async fn from_handler(_room: RoomDeps<Line>, _text: String) -> Result<()> {
    Ok(())
}

/// A note in one language, read from KV (`<id>:<tag>`; `<id>:plain` for the page at its path only)
pub struct Note {
    text: String,
}
hermet::template!(Note, "pages/note.html");

/// `/en/checks/notes/{id}`, `/ja/checks/kept/{id}`: the note in the language of the page; a 404 while it has no text there
async fn note(ctx: context::Page<Lang>) -> Result<Option<Note>> {
    let key = format!("{}:{}", ctx.params().require("id")?, ctx.locale().tag());
    Ok(ctx.shared().kv_text(NOTES, &key).await?.map(|text| Note { text }))
}

/// `/checks/plain/{id}`: at its path only, one entry in the cache
async fn plain(ctx: context::Page<Lang>) -> Result<Option<Note>> {
    let key = format!("{}:plain", ctx.params().require("id")?);
    Ok(ctx.shared().kv_text(NOTES, &key).await?.map(|text| Note { text }))
}

/// A note's text in a language (`en`, `ja`, or `plain` for the page at its path only), and whether to purge the note's
/// pages in that language alone or in every language
#[derive(Deserialize)]
pub struct Translation {
    id: String,
    lang: String,
    text: String,
    every: bool,
}

impl Translation {
    /// The key of the text in KV, and the pages to purge. `None` for an id or a language the checks do not have
    fn plan(&self) -> Option<(String, Vec<Purge>)> {
        if self.id.is_empty() || !self.id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        if self.lang == "plain" {
            return Some((format!("{}:plain", self.id), vec![Purge::Page(Url::local(&format!("/checks/plain/{}", self.id))?)]));
        }
        let lang = Lang::from_tag(&self.lang)?;
        let mut purges = Vec::new();
        for page in ["notes", "kept"] {
            let path = Lang::path(&format!("/checks/{page}/{}", self.id)).ok()?;
            if self.every {
                // A translation added: every language's copy links to it, and the 404 cached where it was missing goes
                purges.extend(Lang::purges(&path));
            } else {
                // One translation changed: that language alone
                purges.push(Purge::Page(lang.url(&path)));
            }
        }
        Some((format!("{}:{}", self.id, lang.tag()), purges))
    }
}

/// `POST /checks/notes`: writes the text and purges, then goes back to the page of the note (303)
async fn write(deps: Deps, _session: Option<Session>, form: FormData) -> std::result::Result<Redirect, Reject> {
    let translation = Translation {
        id: form.get("id").unwrap_or_default().to_string(),
        lang: form.get("lang").unwrap_or_default().to_string(),
        text: form.get("text").unwrap_or_default().to_string(),
        every: form.get("purge") == Some("every"),
    };
    let (key, purges) = translation.plan().ok_or(Reject::BadRequest)?;
    put(deps.bindings().kv(NOTES)?, &key, &translation.text).await?;
    match deps.purge(&purges).await? {
        PurgeOutcome::Done => {}
        // Not purged now: the checks are to see that it was, so say it
        other => return Err(Reject::Internal(worker::Error::RustError(format!("the purge was not done: {other:?}")))),
    }
    Ok(Redirect::to(LocalUrl::new("/checks/api").ok_or(Reject::BadRequest)?))
}

/// The consumer of the queue TRANSLATED: the same as the form, for a translation that arrives by a queue
async fn translated(translation: Translation, deps: QueueDeps) -> std::result::Result<(), Retry> {
    let (key, purges) = translation.plan().ok_or_else(|| Retry::because("a translation of an id or a language the checks do not have"))?;
    put(deps.bindings().kv(NOTES)?, &key, &translation.text).await?;
    match deps.purge(&purges).await? {
        PurgeOutcome::Done => Ok(()),
        other => Err(Retry::because(format!("the purge was not done: {other:?}"))),
    }
}

async fn put(kv: worker::kv::KvStore, key: &str, text: &str) -> Result<()> {
    kv.put(key, text)?.execute().await?;
    Ok(())
}
