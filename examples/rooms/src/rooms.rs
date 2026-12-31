//! The rooms: the route, its messages, and the site's part in a room.
//!
//! A room is one Durable Object, found by the route's ID and the room's name. Hermet's code in it holds the
//! connections: it accepts them, sends and closes. The site's part is the functions below. `choose` runs in the Gate
//! at the handshake and says which room, or refuses. The four callbacks run in the room, and what they are given
//! can answer the sender, send to the whole room, and read and write the room's own storage; none of them is given a
//! socket.

use hermet::{context, ClosedConnection, Connection, Reject, Result, Room, WebSocketRoute};
use serde::{Deserialize, Serialize};

/// The route: its ID, and the types of what it receives from a browser, receives from a handler, and sends to
/// browsers. The manifest registers the route with this constant and the form's handler names a room with it, so a
/// message of another type does not compile.
///
/// The ID names the rooms: `rooms` with the room `lobby` is one object, whatever URL the route is at.
pub const ROOMS: WebSocketRoute<Post, Bell, Line> = WebSocketRoute::new("rooms");

/// What a visitor can say. The words are fixed, so nothing a visitor types reaches the others.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Word {
    Hello,
    Yes,
    No,
    Thanks,
    Bye,
}

/// From a browser: `{"word":"hello"}`. Text that is not this closes the connection (1008) before `message` is called.
#[derive(Deserialize)]
pub struct Post {
    pub word: Word,
}

/// From a handler: the bell was rung (`{}`).
#[derive(Serialize, Deserialize)]
pub struct Bell {}

/// A word and who said it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Said {
    pub who: String,
    pub word: Word,
}

/// To browsers, as JSON with the kind in `kind`.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Line {
    /// To the connection that opened: the last words said in the room, and how often its bell was rung
    Before { said: Vec<Said>, bells: u32 },
    /// To the room: a visitor came
    Joined { who: String },
    /// To the room: a visitor said a word
    Said(Said),
    /// To the room: a visitor left
    Left { who: String },
    /// To the room: the bell was rung, for the `bells`-th time
    Bell { bells: u32 },
}

/// How many words a room keeps for a visitor who comes later
pub const KEPT: usize = 20;

/// A room's name as this site allows it: 1 to 32 lowercase letters, digits and `-`. `None` for anything else.
pub fn room_name(name: &str) -> Option<&str> {
    let ok = (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then_some(name)
}

/// The words a room has kept, with `said` added: the last [`KEPT`].
pub fn kept_with(mut kept: Vec<Said>, said: Said) -> Vec<Said> {
    kept.push(said);
    let over = kept.len().saturating_sub(KEPT);
    kept.drain(..over);
    kept
}

/// What a visitor is called in a room: the beginning of the connection's ID, which Hermet makes for each connection.
fn who(connection_id: &str) -> String {
    format!("visitor {}", &connection_id[..connection_id.len().min(4)])
}

/// At the handshake, in the Gate: the room of the path, or 404 for a name this site does not allow. Who may enter
/// which room is decided here: this site lets everyone into every room. (A site with members reads `session`, and
/// writes `.only_for([…])` on the route.)
pub async fn choose(ctx: context::WebSocket) -> std::result::Result<Room, Reject> {
    room_name(ctx.params().require("room")?)
        .map(Room::named)
        .ok_or(Reject::NotFound)
}

/// In the room: a connection opened. It is told what was said before it came, and the room is told that it came.
pub async fn opened(ctx: context::Room<Line>, connection: Connection<Line>) -> Result<()> {
    let storage = ctx.storage();
    let said = storage.get::<Vec<Said>>("said").await?.unwrap_or_default();
    let bells = storage.get::<u32>("bells").await?.unwrap_or(0);
    connection.reply(&Line::Before { said, bells }).await?;
    ctx.send_to_room(&Line::Joined {
        who: who(connection.id()),
    })
    .await?;
    Ok(())
}

/// In the room: a message from a browser, already read as a `Post`. The word is kept, then sent to the room.
pub async fn message(
    ctx: context::Room<Line>,
    connection: Connection<Line>,
    post: Post,
) -> Result<()> {
    let said = Said {
        who: who(connection.id()),
        word: post.word,
    };
    let storage = ctx.storage();
    let kept = storage.get::<Vec<Said>>("said").await?.unwrap_or_default();
    storage.put("said", &kept_with(kept, said.clone())).await?;
    ctx.send_to_room(&Line::Said(said)).await?;
    Ok(())
}

/// In the room: a connection closed.
pub async fn closed(ctx: context::Room<Line>, connection: ClosedConnection) -> Result<()> {
    ctx.send_to_room(&Line::Left {
        who: who(connection.id()),
    })
    .await?;
    Ok(())
}

/// In the room: a message from a handler (the form below). The count is saved first, then the room is told.
pub async fn from_handler(ctx: context::Room<Line>, _bell: Bell) -> Result<()> {
    let storage = ctx.storage();
    let bells = storage
        .get::<u32>("bells")
        .await?
        .unwrap_or(0)
        .saturating_add(1);
    storage.put("bells", &bells).await?;
    ctx.send_to_room(&Line::Bell { bells }).await?;
    Ok(())
}

/// `POST /bell`: rings the bell of the room named in the form, and sends the browser back to the room's page (303).
/// A form, an `Api::post`, a webhook, a queue's consumer and the scheduled job can send to a room this way.
#[cfg(target_arch = "wasm32")]
pub async fn ring(
    ctx: hermet::context::Form,
    form: hermet::FormData,
) -> std::result::Result<hermet::Redirect, Reject> {
    let room = form
        .get("room")
        .and_then(room_name)
        .ok_or(Reject::BadRequest)?;
    // `Ok` says that the room's callback succeeded; it says nothing of how many visitors the room has
    ctx.room(ROOMS, room)
        .send(&Bell {})
        .await
        .map_err(|e| match e {
            hermet::WebSocketSendError::Stopped => Reject::Unavailable,
            e => Reject::Internal(e.into()),
        })?;
    Ok(hermet::Redirect::to(
        hermet::LocalUrl::new(&format!("/rooms/{room}")).ok_or(Reject::BadRequest)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_names() {
        for ok in ["lobby", "garden", "room-2", "a", &"a".repeat(32)] {
            assert_eq!(room_name(ok), Some(ok));
        }
        for bad in ["", "Lobby", "a b", "a/b", "部屋", &"a".repeat(33)] {
            assert_eq!(room_name(bad), None, "{bad}");
        }
    }

    /// The messages as they travel: JSON text.
    #[test]
    fn the_messages_on_the_wire() {
        let post: Post = serde_json::from_str(r#"{"word":"hello"}"#).unwrap();
        assert_eq!(post.word, Word::Hello);
        // A word that is not one of the five is not a `Post`: Hermet closes such a connection
        assert!(serde_json::from_str::<Post>(r#"{"word":"anything else"}"#).is_err());
        assert_eq!(serde_json::to_string(&Bell {}).unwrap(), "{}");
        let said = Said {
            who: "visitor 3fa2".into(),
            word: Word::Thanks,
        };
        assert_eq!(
            serde_json::to_string(&Line::Said(said.clone())).unwrap(),
            r#"{"kind":"said","who":"visitor 3fa2","word":"thanks"}"#
        );
        assert_eq!(
            serde_json::to_string(&Line::Before {
                said: vec![said],
                bells: 2
            })
            .unwrap(),
            r#"{"kind":"before","said":[{"who":"visitor 3fa2","word":"thanks"}],"bells":2}"#
        );
        assert_eq!(
            serde_json::to_string(&Line::Bell { bells: 3 }).unwrap(),
            r#"{"kind":"bell","bells":3}"#
        );
    }

    #[test]
    fn a_room_keeps_the_last_words() {
        let said = |n: usize| Said {
            who: format!("visitor {n}"),
            word: Word::Yes,
        };
        let kept = (0..KEPT + 5).fold(Vec::new(), |kept, n| kept_with(kept, said(n)));
        assert_eq!(kept.len(), KEPT);
        assert_eq!(
            (kept.first(), kept.last()),
            (Some(&said(5)), Some(&said(KEPT + 4)))
        );
    }
}
