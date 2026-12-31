//! Routes for checks only, in the build of mode local-checks (`tests/local.mjs`): an API, a webhook and a WebSocket
//! route. A site that turns its languages on keeps their URLs: none of them gets a language.

use hermet::{
    context, App, ClosedConnection, Connection, Reject, Result, Room, Verify, WebSocketRoute,
    Webhook, WebhookBody,
};
use serde::{Deserialize, Serialize};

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
    app.api(hermet::Api::get("/checks/api", api))
        .webhook(Webhook::at(
            "/checks/webhook",
            Verify::stripe(SECRET),
            webhook,
        ))
        .websocket(
            hermet::websocket_route!(ECHO, "/checks/rooms/{room}/ws", choose)
                .opened(opened)
                .message(message)
                .closed(closed)
                .from_handler(from_handler),
        )
}

#[derive(Serialize)]
pub struct Answer {
    route: &'static str,
    q: Option<String>,
}

async fn api(ctx: context::ApiGet) -> std::result::Result<Answer, Reject> {
    Ok(Answer {
        route: "api",
        q: ctx.query().get("q").map(str::to_string),
    })
}

#[derive(Deserialize)]
struct Event {
    id: String,
}

async fn webhook(_ctx: context::Webhook, body: WebhookBody) -> std::result::Result<(), Reject> {
    let event: Event = body.json()?;
    if event.id.is_empty() {
        return Err(Reject::BadRequest);
    }
    Ok(())
}

async fn choose(ctx: context::WebSocket) -> std::result::Result<Room, Reject> {
    Ok(Room::named(ctx.params().require("room")?))
}

async fn opened(_ctx: context::Room<Line>, connection: Connection<Line>) -> Result<()> {
    connection
        .reply(&Line::Hello {
            room: "echo".to_string(),
        })
        .await?;
    Ok(())
}

async fn message(
    _ctx: context::Room<Line>,
    connection: Connection<Line>,
    text: String,
) -> Result<()> {
    connection.reply(&Line::Heard { text }).await?;
    Ok(())
}

async fn closed(_ctx: context::Room<Line>, _connection: ClosedConnection) -> Result<()> {
    Ok(())
}

async fn from_handler(_ctx: context::Room<Line>, _text: String) -> Result<()> {
    Ok(())
}
