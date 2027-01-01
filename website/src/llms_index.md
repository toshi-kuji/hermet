# Hermet

> Hermet is a Rust web framework for Cloudflare Workers. HTML that is the same for everyone is cached, the parts that differ per user are streamed apart from it as Server Islands, and the build checks the boundary between the two. Pages are HTML templates bound to Rust types; behavior in the browser is added with Client Islands (Custom Elements). The `hermet` command checks, builds, runs locally and deploys a site without Node.js or Wrangler.

Hermet is under active development and its API will change. The guide below is for people who use Hermet and Cloudflare Workers for the first time; it assumes the basics of Rust and HTML. The README in the repository holds the detailed rules and limits of each feature.

The four roles:

- Gate (`hermet::gate()`): Authenticate and authorize requests.
- Shared Renderer (`hermet::shared_renderer()`): Render shared HTML and cache it at the edge.
- Server Islands (`context::ServerIsland`): Render and stream personalized content.
- Client Islands (custom elements): Add JavaScript with custom elements.

Where does your data belong?

- The same for everyone: shared HTML. A page's Load reads it with `context::Page` and `Shared`.
- Different for each person: Server Islands.
- Decided by the server, and it matters on each request: Server Islands.
- Secondary display state: Client Islands, in `data-*`.
- State of an interaction in progress (ephemeral): Client Islands, in `data-*`.

Share public content. Stream personalized content. Keep ephemeral state in the DOM. A `data-*` attribute can be changed in the browser: always check a value that a decision rests on (a price, a permission, a balance) on the server.

<!-- chapters -->

## Reference

- [README](https://github.com/toshi-kuji/hermet/blob/main/README.md): The full rules of every feature, including the ones the guide leaves out: webhooks, middleware, scheduled jobs, `redirect_with`, the languages of a site (`#[derive(hermet::Locale)]`, `App::locales`), trusted HTML, audio and video, the settings in `cloudflare.rs`.
- [The whole guide in one file](https://hermet.build/llms-full.txt): Every chapter above as one Markdown file, for reading the guide in a single request.
- [Guide front page](https://hermet.build/guide): The contents of the guide as a web page.
- [Security](https://hermet.build/security): How Hermet handles caching, authentication, and browser security.
- [Questions and answers](https://hermet.build/faq): Short answers to single questions: what Hermet is for, how the cache and the Islands work, and the tools it needs.

## Samples

- [examples/min-form](https://github.com/toshi-kuji/hermet/tree/main/examples/min-form): The smallest form site, the step after `hermet new`: a contact page, the form's handler and a thank-you page. No storage.
- [examples/contact](https://github.com/toshi-kuji/hermet/tree/main/examples/contact): A contact form that notifies the owner by email: the email binding restricted to one inbox, an exact limit in D1 on how many emails are sent (`Limit::exact`), and a Rate Limiting brake at the form's entrance.
- [examples/queue](https://github.com/toshi-kuji/hermet/tree/main/examples/queue): Background jobs with Cloudflare Queues: a form that queues jobs and answers at once, a consumer that retries, and a second consumer on the dead letter queue.
- [examples/inbox](https://github.com/toshi-kuji/hermet/tree/main/examples/inbox): A site that receives email: each message goes to R2 as it arrives, and a queue hands it to a consumer that runs afterwards.
- [examples/summaries](https://github.com/toshi-kuji/hermet/tree/main/examples/summaries): A model of Workers AI that summarizes posts: a form that answers at once, a queue's consumer that calls the model, a brake in front of the calls, and the answers for `hermet dev` in `dev/ai.json`.
- [examples/counter](https://github.com/toshi-kuji/hermet/tree/main/examples/counter): A Durable Object that counts: the class written with workers-rs, a form's handler that calls it, and a Server Island that shows its number.
- [examples/rooms](https://github.com/toshi-kuji/hermet/tree/main/examples/rooms): Rooms on a WebSocket route: the route with the types of its messages, the callbacks that run in a room, a Client Island that opens the connection, and a form whose handler sends to a room.
- [examples/login](https://github.com/toshi-kuji/hermet/tree/main/examples/login): Logging in with a one-time code sent by email, with no password stored: the flow declared in the manifest (`EmailLogin`), its two forms and a page for members only.
- [examples/knowledge-base](https://github.com/toshi-kuji/hermet/tree/main/examples/knowledge-base): Cached articles, search with a Client Island and a GET API, a download that needs login, and posting with an editor's review.
- [examples/status](https://github.com/toshi-kuji/hermet/tree/main/examples/status): Pages rendered at build time and pages rendered on each request in one site, with D1 tables made by `hermet d1 migrate`.
- [examples/shop](https://github.com/toshi-kuji/hermet/tree/main/examples/shop): A shop with a product list, product pages, a cart, members-only pages, offers per member type and login. Server Islands and Client Islands together.
- [examples/programs](https://github.com/toshi-kuji/hermet/tree/main/examples/programs): APIs for programs outside the browser: a key per customer, one token in a secret, and a small MCP server.
- [examples/upload](https://github.com/toshi-kuji/hermet/tree/main/examples/upload): a photo wall: an HTML form with a file, stored in R2 as it arrives.
- [examples/images](https://github.com/toshi-kuji/hermet/tree/main/examples/images): photos at several widths (`App::images`), made by Cloudflare Images: from R2 and from `assets/`.
- [examples/law](https://github.com/toshi-kuji/hermet/tree/main/examples/law): A large site for reading statutes: Japanese fonts, audio and webhooks.
- [examples/guide](https://github.com/toshi-kuji/hermet/tree/main/examples/guide): Static generation with the render program in a package of its own.
- [examples/prerender-worker](https://github.com/toshi-kuji/hermet/tree/main/examples/prerender-worker): Static generation with the render program in the site's own package.
