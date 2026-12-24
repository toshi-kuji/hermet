## Chapter 31 review — A line arrives without a click

### Message delivery flow (B → server → A)

During the reading group, Tanaka’s browser (profile A) never polled the server. Yet the moment Suzuki’s browser (profile B) sent “Give me a minute,” “Squirrel　Give me a minute” appeared on A’s screen. Here is the end-to-end flow:

| Component | Action |
|---|---|
| Both browsers | Opened `/read/rust` and each established a WebSocket connection to `/talk/rust` |
| Gate | Verified Origin, member authentication, and rate limit, then routed both into the same room `(talk, rust)` via `choose` |
| B’s browser | Confirmed `readyState === WebSocket.OPEN`, encoded the message with `JSON.stringify`, and sent it |
| Room (server) | `share` validated the message against the allowlist and attached a nickname from `sender.user()` |
| Room (server) | Broadcast the JSON string to every connection in the room via `ctx.send_to_room` |
| Both browsers | Decoded `JSON.parse(event.data)` in the `message` listener and appended it to `<ol>` |

If a message fails to appear on A, check in order: (1) both browsers are in the same book room, (2) both showed “Connected.” before clicking, and (3) whether the message reached sender B. If B immediately switches to “Connection closed” upon clicking, the server rejected the outbound frame—check for a missing `JSON.stringify` (close code `1008`).

### Comparison across Chapters 12, 19, 30, and 31 (storage vs. screen updates)

Filling in the Chapter 31 row left blank in 31-1 completes the comparison across all four implementations:

| Counter | Whose screen? | What changes? | Where’s the count? |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the person clicked | The displayed book count for the box whose button they clicked | Only a variable in that tab (not shared with the server, other tabs, or reloads) |
| Chapter 19 — Done button | The person who clicked sees it on returning to the list; other tabs and users see it on reload | The list of unfinished tasks and the completed task count | The `tasks` table in D1 (shared across tabs and server restarts) |
| Chapter 30 — Shared counter | The person who clicked sees it on returning to the home page; other users see it on reload | “Books we’ve read together” total for the morning reading group | Storage of the single `Tally` selected by name `morning` (key `"count"`), serialized one request at a time |
| Chapter 31 — Reading group message button | Everyone currently connected to the same book room (both sender and idle readers, immediately) | One line appended to `<ol>` | Not persisted on the server; lives only in each browser’s `<ol>` (not delivered to latecomers or after reload) |

Chapters 19 and 30 persist state on the server but require other screens to reload; Chapter 31 pushes updates to open screens immediately without persisting history on the server. Unlike Chapter 30, where reloading resolves a count gap, reloading cannot reconcile the line-count gap in Figure 31-9 because the server keeps no history. When you need both persistence and live push, combine Chapter 30’s storage and Chapter 31’s WebSocket broadcast inside the same Durable Object.

### Check your understanding

1. We put `.only_for([MEMBER])` on the reading group page. Why put the same setting on the WebSocket endpoint?
2. A request for `/talk/rust` arrives with a member’s cookie from a page on a different site, without a bookstore page open. What will the Gate do, and why?
3. Which two names have to match for people to end up in the same room to discuss a book?
4. The words on the button don’t include the speaker’s name. Where did we add the “Squirrel” you saw on the screen, and what did we base it on?
5. Both screens have just gained the same message. But it’s line two on the left and line one on the right. Did we send it to the wrong place?
6. Explain the difference between reloading after clicking “Leave room” and reloading after logging out in another tab.
7. After connecting to an endpoint with `.limit(Limit::brake(BRAKE).per_client())`, you click the message button 100 times. Will you get turned away with a 429?

### Answers and explanations

#### 1 Independent authentication on page and WebSocket

Fetching the HTML page and initiating the WebSocket handshake are separate requests. To block direct URL connections and connections attempted after logout, the Gate must verify the member session again on the WebSocket endpoint.

#### 2 Blocking cross-site connections via Origin check

The Gate refuses the request with `403` and does not connect to the room. Because a WebSocket handshake is a cookie-bearing GET that any site’s page can initiate, the Gate accepts only requests whose `Origin` matches this site and rejects cross-site requests as well as requests with a missing or `null` `Origin`.

#### 3 The two identifiers that determine a room

The WebSocket endpoint ID (`"talk"` in `WebSocketRoute::new("talk")`) and the room name returned by `choose` (`"rust"` in `Room::named("rust")`).

#### 4 Server-side nickname assignment

On the server, `meeting::share` reads the connection’s user ID via `sender.user()` and maps `member-2` to “Squirrel.” Email addresses are never included in broadcast messages.

#### 5 Line-count differences across screens

No delivery error occurred. If the reader on the right joined after the reader on the left sent a message, the right screen has one fewer line because the room does not backfill past messages.

#### 6 Leaving the room vs. logging out

“Leave room” closes only that WebSocket connection (`event.code: 1000` locally), leaving the session valid so reloading reconnects to the room. Logging out in another tab ends the session and closes bound connections (`event.code: 4401` locally), so reloading redirects to the login page.

#### 7 What rate limiting counts

No. WebSocket `.limit` counts only handshakes, not messages sent after connecting. A `429` occurs only when repeatedly reloading and reconnecting (connections to different rooms of the same route are counted together).

### Key terms

#### Real-time communication basics

| First seen | Term | Memory aid |
|---|---|---|
| 31-1 | Polling | Periodically asking the server from the client for new updates |
| 31-1 | WebSocket | Protocol allowing bidirectional messaging at any time while a connection stays open |
| 31-1 | ws | Unencrypted WebSocket URL scheme (for local `http`) |
| 31-1 | wss | TLS-encrypted WebSocket URL scheme (for deployed `https`) |
| 31-1 | Chat | Feature for exchanging short messages immediately among participants |
| 31-2 | Handshake | Initial HTTP exchange that upgrades to a WebSocket connection |
| 31-2 | Room | Unit grouping WebSocket connections for the same topic (backed by a Durable Object) |

#### Endpoint configuration

| First seen | Term | Memory aid |
|---|---|---|
| 31-2 | .websockets(WebSockets::Enabled) | Enables Hermet’s WebSocket support on the Worker |
| 31-2 | hermet::websocket_classes! | Macro registering Hermet’s two Durable Objects classes (per-room and per-member) |
| 31-2 | WebSocketRoute | Type pairing an endpoint ID with the three directional message types |
| 31-2 | .websocket() | Registers a single WebSocket endpoint on the app |
| 31-2 | hermet::websocket_route! | Macro binding a `WebSocketRoute` constant, URL path, and room-selection function |
| 31-2 | .limit() for WebSocket | Caps handshake attempts, counted for the whole route and not for each room (does not count messages) |
| 31-2 | .message() for WebSocket | Sets the handler called whenever a message arrives from a browser |

#### Room separation and templates

| First seen | Term | Memory aid |
|---|---|---|
| 31-3 | Room | Type representing the target room for a connection |
| 31-3 | Room::named | Function that selects a target room by name |
| 31-3 | let ... else | Rust syntax that unpacks a matching pattern or exits early in `else` |
| 31-3 | data-book | Custom HTML data attribute passing the short book slug to JavaScript |
| 31-3 | dataset | JavaScript property for reading and writing `data-*` attributes |

#### Server-side broadcast

| First seen | Term | Memory aid |
|---|---|---|
| 31-4 | context::Room | Type of the context received by a room’s handlers, with room-wide operations such as broadcasting |
| 31-4 | Connection | Handle representing a single sender connection for identity lookup or direct reply |
| 31-4 | .user() | Returns the authenticated user ID from the handshake as `Option<&str>` |
| 31-4 | .send_to_room() | Broadcasts a message to all connections in the current room |

#### Browser send, receive, and close handling

| First seen | Term | Memory aid |
|---|---|---|
| 31-4 | JSON.stringify | Serializes a JavaScript value to a JSON string (omitting it causes server disconnect) |
| 31-4 | JSON.parse | Parses a JSON string back into a JavaScript value |
| 31-5 | new WebSocket | Constructor that opens a WebSocket connection to a target URL |
| 31-5 | new URL | Builds a full `ws:` / `wss:` URL from the current page address (for older browsers) |
| 31-5 | open event | Fires when the WebSocket connection is established |
| 31-5 | message event | Fires when a message arrives from the server |
| 31-5 | event.data | Payload carried by a `message` event |
| 31-5 | readyState | Current state of the WebSocket connection |
| 31-5 | WebSocket.OPEN | Constant indicating the connection is open and ready to send |
| 31-5 | .send() | Sends a message over the WebSocket connection |
| 31-5 | .close() | Initiates closing the WebSocket connection from the client |
| 31-5 | close event | Fires when the connection closes (including refused handshakes) |
| 31-6 | event.code | Numeric close reason code on `close` events (`4401` on session end) |

### On to the next chapter

In this chapter, you maintained persistent WebSocket connections between browsers and the server. For infrequent, irregular external events—such as warehouse restock notifications—keeping a persistent connection open is unnecessary; instead, the external service sends an HTTP POST only when an event occurs. In the next chapter, you will implement Webhook reception with signature verification and deduplication.

Next up — Chapter 32 — Receiving notifications from other services
