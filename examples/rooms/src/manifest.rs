//! The manifest: two pages, one form, and the WebSocket route.

use hermet::{App, Form, Limit, Page};

use crate::{pages, rooms};

pub fn app() -> App {
    App::new(hermet::generated!())
        // Both pages are the same for everyone and stay cached until the next deploy. What happens in a room is not
        // in the page: it arrives over the connection the page's Client Island opens
        .page(Page::at("/", hermet::html!("pages/home.html")).until_deploy())
        .page(Page::at("/rooms/{room}", pages::room::load).until_deploy())
        // The form's handler sends a message to a room. Hermet checks the Origin before calling it
        .form(
            Form::at("/bell", rooms::ring)
                .limit(Limit::brake(crate::bindings::BELL_BRAKE).per_client()),
        )
        // The route. The Gate answers the handshake: it checks that it comes from a page of this site, calls
        // `rooms::choose`, and passes the connection to the room's object, where the callbacks run
        .websocket(
            hermet::websocket_route!(rooms::ROOMS, "/rooms/{room}/ws", rooms::choose)
                .limit(Limit::brake(crate::bindings::CONNECT_BRAKE).per_client())
                .max_connections_per_room(8)
                .messages_per_connection(30, hermet::Per::Minute)
                .opened(rooms::opened)
                .message(rooms::message)
                .closed(rooms::closed)
                .from_handler(rooms::from_handler),
        )
}
