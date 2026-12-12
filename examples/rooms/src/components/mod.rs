//! What pages share. `room.html` is a Client Island: its HTML is rendered with the page, and its `<script>` runs in
//! the browser.

/// The room on the page: the custom element `<x-room>`, with the name of the room it connects to.
pub struct RoomIsland {
    pub room: String,
}
hermet::template!(RoomIsland, "components/room.html");
