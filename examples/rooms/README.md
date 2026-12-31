# examples/rooms

Rooms on a WebSocket route. Everyone who has a room's page open is in the room: a word sent from one window appears
in the others as it is sent, and the visitors of another room see none of it. A form rings the room's bell, which
reaches the room the same way.

Nothing a visitor types is stored or shown to others: a visitor sends one of five words, with a button.

| File | What it is |
|---|---|
| `cloudflare.rs` | The state of the site's WebSocket routes: `.websockets(WebSockets::Enabled)`. One mode; nothing is read from the environment |
| `src/rooms.rs` | The route's typed constant (`ROOMS`) with the three types of its messages, the function that chooses the room at the handshake, the four callbacks that run in the room, and the form's handler that sends to a room |
| `src/manifest.rs` | The two pages, `Form::at("/bell", rooms::ring)`, and the route at `/rooms/{room}/ws` |
| `src/lib.rs` | The entries of the Worker (the Gate and the Shared Renderer), and Hermet's two Durable Object classes for the routes: `hermet::websocket_classes!(manifest::app());` |
| `src/components/room.html` | The Client Island `<x-room>`: it opens the connection from the page, shows what arrives, and sends a word when a button is pressed |
| `src/pages/` | The home page and a room's page. Their HTML is shared and cached; nothing that is said in a room is in it |
| `tests/local.mjs` | The handshake, the rooms and the form on `hermet dev`, with a WebSocket client on a plain socket |
| `tests/browser.cjs` | The same site in Chromium: two windows on one room, one on another, and keyboard focus and scrolling on the message log |

## What happens

1. `GET /rooms/lobby`: the page's HTML comes from the cache. It has the room's name and the Client Island, and it is
   the same for everyone.
2. The Client Island opens a WebSocket to `/rooms/lobby/ws`. The Gate answers the handshake: it checks that the
   handshake comes from a page of this site (another site's page gets 403), then calls `rooms::choose`, which answers
   with the room (`Room::named("lobby")`) or refuses (404 for a name this site does not allow).
3. The Gate passes the connection to the room's object: one Durable Object for the route `rooms` and the room `lobby`.
   Hermet's code in it accepts the connection and holds it. The site's code never gets a socket.
4. In the room, `rooms::opened` runs: it answers the new connection with what the room kept
   (`connection.reply(&Line::Before { … })`) and tells the room that a visitor came (`room.send_to_room(…)`).
5. A button sends `{"word":"hello"}`. Hermet reads it as the route's type for messages from a browser (`Post`) and
   calls `rooms::message`, which keeps the word in the room's storage and sends it to the room. Text that is not a
   `Post` closes the connection (1008) and reaches no callback.
6. "Ring the bell" is a form (`POST /bell`). Its handler sends a message to the room it names:
   `ctx.room(ROOMS, room).send(&Bell {}).await`. In the room, `rooms::from_handler` counts the bell and tells the
   room. The Client Island sends the form itself, so the page stays as it is and the bell arrives over the
   connection, as it does for everyone else. When the form is not answered with its redirect (503 while the routes
   are stopped, or the site cannot be reached), the Island says that the bell was not rung.
7. A connection that ends (a deploy restarts the room, the network drops) is opened again by the Client Island, a
   little later each time. The room then answers with what it kept.

The route has three types, and they differ: `Post` from a browser, `Bell` from a handler, `Line` to browsers. The
route's constant carries them (`WebSocketRoute<Post, Bell, Line>`), so a handler that sends anything but a `Bell`
does not compile, and a callback receives a value, not text. On the wire each message is JSON text.

Who may enter which room is the site's to decide, in `rooms::choose`. This site lets everyone into every room. A
site with members reads the session there and writes `.only_for([…])` on the route; the connections of a member are
then closed when the session ends.

## Request limits

The Gate applies separate limits of 30 bell requests and 30 WebSocket handshakes per minute per connecting IP.
Each counter covers all rooms. A refusal returns 429. This leaves room for reconnecting after a network
interruption. Cloudflare counts approximately per location. The local binding counts exactly.
Each room accepts eight simultaneous connections. A single visitor can occupy all eight places. A full room answers new handshakes with 429.
Each connection can send thirty messages per clock minute. The next message closes it with code 1008.
A new connection starts a new message count and uses another handshake.

## Try it locally

```sh
cargo test --locked -p hermet-rooms      # the room names, the messages as JSON, the words a room keeps (3 tests)
hermet build
hermet dev --no-build                    # http://127.0.0.1:8787 : open a room in two windows
sh ../../scripts/with-hermet-dev.sh 8807 / default node tests/local.mjs                             # 29 checks
sh ../../scripts/with-hermet-dev.sh 8807 / default node tests/browser.cjs http://127.0.0.1:8807    # 27 checks, needs Playwright
```

`hermet dev` runs Hermet's two classes in the same local Worker as the site and says so when it starts:

```
  WebSocket routes: on. Hermet's two classes run in the local Worker, and what the rooms store is kept with the storage below
```

What a room kept (its last 20 words and the count of its bell) is under `.hermet/dev/default/state`, with the other
local storage: it is still there at the next `hermet dev`, and `hermet dev --fresh` starts with empty rooms.

## Deploy it

Nothing has to be created at Cloudflare first. The first deploy creates Hermet's two classes, and says so:

```sh
hermet deploy
```

```
Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):
  Durable Object classes created: HermetWebSocketRegistry, HermetWebSocketRoom
```

A deploy can close the connections of a room in use; the page connects again.

To stop the routes and keep what the rooms stored, write `.websockets(WebSockets::DisabledKeepData)` and deploy: a
handshake is then answered 503 and a handler's send is refused, and `WebSockets::Enabled` brings the rooms back with
their data. `WebSockets::DeleteData` deletes the two classes with everything the rooms stored, which cannot be
undone; the build stops while the manifest still registers a route.

This sample is not deployed as a demo.
