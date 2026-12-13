## Chapter 31 review — A line arrives without a click

### Squirrel says “Give me a minute”

Since the reading group started, the browser at Tanaka’s seat, A, hasn’t once asked “Any new messages?” Yet when Squirrel sent “Give me a minute” from Suzuki’s seat, B, another line appeared on A’s screen. What happened where?

| Where | What happened |
|---|---|
| Both browsers | Opened the book’s page and each connected to `/talk/rust` at the same store |
| Gate | Checked that the requests came from bookstore pages, that the readers were members, and that they hadn’t made too many attempts, then used `choose` to show them both to the same room |
| B’s browser | Turned the words for the button B clicked into JSON and sent them |
| Room | `share` checked the incoming words and added a nickname based on the member identified by the connection |
| Room | Sent the message to both people in the same room with `send_to_room` |
| Both browsers | Added the incoming message to the list on the `message` event |

If nothing appeared on A’s screen, first compare the book titles. Next, check that you waited for “Connected.” on both screens before clicking. Third, did the message make it back to B, the person who spoke? You can gather clues separately for the trip to the store and the trip back to both readers. If B’s screen changed to “Connection closed” the instant you clicked, the message was refused on the way out. Check for `JSON.stringify` before the send.

### What changes, and on whose screen?

Let’s put the rows for Chapter 30 and this chapter into the table we started in the Chapter 12 review and added to in Chapter 19. We can finally fill in the last row we left blank in 31-1.

| Counter | Whose screen? | What changes? | Where’s the count? |
|---|---|---|---|
| Chapter 12 — Counting button | Only the tab where the person clicked | The displayed book count for the box whose button they clicked | Just a variable in that tab. It never reaches the server, the next tab, or even the same tab after reloading |
| Chapter 19 — Done button | The person who clicked sees it on returning to the list. Other tabs and other people see it when they reopen the page | The list of unfinished tasks and the count of completed tasks | The `tasks` table in D1. You get the same count whichever tab you reopen it in, even after restarting the server |
| Chapter 30 — Shared counter | The person who clicked sees it on returning to the home page. Other people see it when they reload. Each sees the total at that instant | “Books we’ve read together” for the morning reading group | The storage of the one `Tally` we chose by the name `morning` (key `"count"`). However many people click at once, each request adds one, and every screen reads the same single count |
| Chapter 31 — Reading group message button | Everyone connected to the same book’s room at the time, as soon as the message arrives, whether they clicked or did nothing | One more line in the list of messages | Nowhere at the store. The line lives only in each browser’s `ol`. It won’t reach anyone who comes later or reloads |

We can put it in a sentence. The bookstore keeps no record of reading group messages, and only the people connected to the same book’s room at the time get a line on their screens, without anyone reopening the page.

In Chapters 19 and 30, the bookstore kept the correct count but other people’s screens stayed the same until they reloaded. In this chapter other people’s screens change without anyone reopening the page, but nothing stays at the store. The rightmost column looks a lot like Chapter 12's row. A line that arrives exists only in the browser. The difference is that the count in Chapter 12 never left the tab where the person clicked, while the line in this chapter went through the bookstore and into the browsers of everyone in the same room.

The one-book difference between four books on the left and three on the right in Chapter 30, and the one-line difference in Figure 31-9 in this chapter, both came from the two readers looking at different times. In Chapter 30 the difference disappeared when the reader on the right reloaded. The store had the right count. In this chapter, no matter how many times B reloads, B can’t make up that difference. The store doesn’t have the earlier messages B missed. Keep a record, or deliver a message? When you want both, you can combine both jobs in one room, keeping a record at the store as in Chapter 30 and sending to the people connected as in this chapter.

### Check your understanding

1. We put `.only_for([MEMBER])` on the reading group page. Why put the same setting on the WebSocket endpoint?
2. A request for `/talk/rust` arrives with a member’s cookie from a page on a different site, without a bookstore page open. What will the Gate do, and why?
3. Which two names have to match for people to end up in the same room to discuss a book?
4. The words on the button don’t include the speaker’s name. Where did we add the “Squirrel” you saw on the screen, and what did we base it on?
5. Both screens have just gained the same message. But it’s line two on the left and line one on the right. Did we send it to the wrong place?
6. Explain the difference between reloading after clicking “Leave room” and reloading after signing out in another tab.
7. After connecting to an endpoint with `.limit(Limit::brake(BRAKE).per_client())`, you click the message button 100 times. Will you get turned away with a 429?

### Answers and explanations

#### 1 Two entrances

Getting the page and asking to connect are separate requests. However someone learned the address, the Gate checks membership again when they connect.

#### 2 Check where the request came from

The Gate refuses the request with 403 and doesn’t connect it to the room. The handshake is a GET sent with cookies, and browsers can open WebSocket connections from pages on any site. By letting through only requests it can tell came from the store’s own pages (with the store’s `Origin`), the Gate keeps other sites’ pages from using a member’s cookie to connect. It also refuses requests with no `Origin`.

#### 3 The pair that picks the same room

The WebSocket endpoint ID and the room name chosen there. In this store one such pair is `talk` and `rust`.

#### 4 Where we decide on a nickname

At the store, `share` read the user ID from `sender.user()` and added “Squirrel” for `member-2`. We didn’t put the member’s email address in the message.

#### 5 Line counts on two screens

The line counts alone don’t tell us there was a delivery mistake. The reader on the right may have joined after the one on the left said something. Our room has no way to go back and deliver messages from before someone joined.

#### 6 Leaving and signing out

Leaving the room closed one connection. With a valid session you can join that book’s group again. If you’ve signed out, you get the sign-in screen when you try to open the page. Locally, the connection on the side that signed out closed with `event.code` 4401.

#### 7 We count handshakes

No. The `.limit` setting counts handshakes. Clicking to send messages once you’re connected doesn’t add to that count. You’ll get a 429 if you keep reloading and reconnecting too often.

### Key terms

#### Connecting to talk

| First seen | Term | Memory aid |
|---|---|---|
| 31-1 | Polling | Going to ask for new information from time to time |
| 31-1 | WebSocket | A way for either side to send messages whenever it’s ready while a connection stays open |
| 31-1 | ws | The scheme for a WebSocket connection without encryption |
| 31-1 | wss | The WebSocket scheme that protects the contents from being read along the way |
| 31-1 | Chat | A place to exchange short messages right away |
| 31-2 | Handshake | Here, the exchange from asking to keep talking over WebSocket to starting the connection |
| 31-2 | Room | A place that keeps the connections of people talking together |

#### Setting up an endpoint

| First seen | Term | Memory aid |
|---|---|---|
| 31-2 | .websockets(WebSockets::Enabled) | Makes Hermet’s WebSocket features available to the Worker |
| 31-2 | hermet::websocket_classes! | A macro that sets up the two Durable Objects classes Hermet uses for WebSocket |
| 31-2 | WebSocketRoute | A type that groups an endpoint ID with the types of values exchanged |
| 31-2 | .websocket() | A method to register one WebSocket endpoint with the app |
| 31-2 | hermet::websocket_route! | A macro connecting the endpoint constant, path pattern, and function that chooses a room |
| 31-2 | .limit() for WebSocket | Caps the number of handshakes accepted at the endpoint. Messages don’t count |
| 31-2 | .message() for WebSocket | Sets the function to call when a message arrives from a browser |

#### Choosing a book and a room

| First seen | Term | Memory aid |
|---|---|---|
| 31-3 | Room | The type representing the room a connection is headed for |
| 31-3 | Room::named | A function to pick a destination room by name |
| 31-3 | let ... else | Get the contents if a value matches the pattern, or stop there if it doesn’t |
| 31-3 | data-book | An attribute that holds the book’s short name for JavaScript |
| 31-3 | dataset | Where JavaScript can read and write attributes starting with data- |

#### Sending within a room

| First seen | Term | Memory aid |
|---|---|---|
| 31-4 | RoomDeps | A type giving us tools we can use in the current room |
| 31-4 | Connection | A type for learning about one connection or replying just to that person |
| 31-4 | .user() | A method that returns the user ID checked when the connection opened, wrapped in Some if there is one |
| 31-4 | .send_to_room() | A method to send a message to everyone in the current room |

#### Sending and receiving in the browser

| First seen | Term | Memory aid |
|---|---|---|
| 31-4 | JSON.stringify | A method that turns a JavaScript value into a JSON string. Forget it here and the whole connection closes |
| 31-4 | JSON.parse | A method that turns a JSON string back into a JavaScript value |
| 31-5 | new WebSocket | Creates an object to handle a connection to a given destination and asks to connect |
| 31-5 | new URL | Builds a full URL from a page address. We can use it to make a ws or wss URL for older browsers |
| 31-5 | open event | Says the WebSocket connection has opened |
| 31-5 | message event | Says a message has arrived over the connection |
| 31-5 | event.data | Where you’ll find the message you received |
| 31-5 | readyState | The current state of the connection as seen by the browser |
| 31-5 | WebSocket.OPEN | A value meaning the WebSocket connection is open and ready to send |
| 31-5 | .send() | A method to ask the browser to send a message to the other end of a connection |
| 31-5 | .close() | A method to start the process of closing a connection |
| 31-5 | close event | Says the connection has closed. You get this even when a request to connect is refused |
| 31-6 | event.code | A number on the close event indicating why the connection closed. Hermet sends 4401 when the session ends |

### On to the next chapter

“I’d like to buy a copy of the book we all read today for my little sister too. When will you have more?” That’s what someone asked Aki as the reading group was ending.

Inside the bookstore, we could send word over an open connection the moment someone spoke. This time the news might come tomorrow or a week from now. Could we have the warehouse get in touch just when the books arrive, without having to keep the store and warehouse connected the whole time?

Next up — Chapter 32 — Receiving notifications from other services
