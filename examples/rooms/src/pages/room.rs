//! A room's page. Its HTML is the same for everyone and cached: it has the room's name and the Client Island
//! (`src/components/room.html`), which opens the connection once the page is in the browser. What is said in the room
//! arrives over that connection and is never in the page's HTML.

use hermet::{context, Markup, Result};

use crate::components::RoomIsland;

pub struct RoomView {
    room: String,
    island: Markup,
}
hermet::template!(RoomView, "pages/room.html");

/// 404 for a name this site does not allow: the same rule as the route's function (`rooms::choose`).
pub async fn load(ctx: context::BundledPage) -> Result<Option<RoomView>> {
    let Some(room) = ctx.params().get("room").and_then(crate::rooms::room_name) else {
        return Ok(None);
    };
    Ok(Some(RoomView {
        room: room.to_string(),
        island: Markup::of(&RoomIsland {
            room: room.to_string(),
        }),
    }))
}
