# examples/counter

A Durable Object that counts. A form's handler asks the object to add one, and the page shows the number. Two forms
sent at the same moment are both counted: Cloudflare runs one instance of the class per name and hands it its requests
in order, so no lock and no database transaction is written.

Nothing a visitor types is stored or shown: the form has one button.

| File | What it is |
|---|---|
| `cloudflare.rs` | The binding the handlers call the class through (`COUNTER`, a `DurableObject`), and the class with where its objects keep their data (`exports::durable_object("Counter").storage("sqlite")`). One mode; nothing is read from the environment |
| `src/counter.rs` | The class (`#[durable_object] pub struct Counter`, written with workers-rs), and the two functions that call it: `add` for the form, `read` for the page |
| `src/manifest.rs` | The page `/` and `Form::at("/", counter::add)` |
| `src/lib.rs` | The entries of the Worker (the Gate and the Shared Renderer). The class needs no entry of its own: `#[durable_object]` has the Worker export it |
| `src/pages/` | The page. Its HTML is shared and cached; the number is a Server Island, which asks the object on each request |
| `tests/local.py` | The flow on `hermet dev`, with 20 forms sent at once |
| `tests/kept.py` | The number across two runs of `hermet dev`, and `--fresh` |

## What happens

1. `POST /`: Hermet checks that the POST comes from this site, then calls `counter::add`.
2. `add` takes the namespace of the class's objects from the binding
   (`deps.bindings().durable_object(bindings::COUNTER)?`, workers-rs's `ObjectNamespace`), picks the object named
   `home` (`get_by_name`), and sends it a request (`fetch_with_str("https://counter/add")`). Only the path of that URL
   matters: the request goes to the object, not to the network.
3. The object's `fetch` reads the number from its own storage, adds one, writes it back and answers with it. The
   handler answers 303 back to the page.
4. `GET /`: the page's HTML comes from the cache. Its Server Island `count` runs for each request and asks the same
   object for the number (the path `/`), which changes nothing.

Another name in step 2 would be another object, with a number of its own: a counter per page, per room, per member.

The page's `load` cannot call the class: what a shared, cached page is rendered from (`Shared`) has no Durable Object.
The Server Island can, because it runs for the request and its HTML is not shared.

## Try it locally

```sh
cargo test --locked -p hermet-counter    # the paths the class answers (1 test)
hermet build
hermet dev --no-build                    # http://127.0.0.1:8787
sh ../../scripts/with-hermet-dev.sh 8802 / default python3 tests/local.py   # 7 checks, on fresh local storage
python3 tests/kept.py                    # 6 checks: starts hermet dev three times, on port 8803
```

`hermet dev` runs the class in the same local Worker as the site and says so when it starts:

```
  Durable Object COUNTER: local (the class Counter); its objects are kept with the storage below
```

The number is kept under `.hermet/dev/default/state`, with the other local storage: it is still there at the next
`hermet dev`, and `hermet dev --fresh` starts from 0.

## Deploy it

Nothing has to be created at Cloudflare first. The first deploy that declares the class creates it, and says so:

```sh
hermet deploy
```

```
Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):
  Durable Object classes created: Counter
```

Later deploys leave the class and its objects as they are. Two changes are written in `cloudflare.rs`, and the deploy
that carries one out says what was done as soon as the Worker is uploaded, also when a later step of it fails:

- **Renaming the class.** Rename the type in `src/counter.rs`, declare the new name, say where the old one went, and
  name the new class in the binding. The objects and their data become the new class's.

  ```rust
  .env(COUNTER, bindings::durable_object().export_name("Room"))
  .exports([
      exports::durable_object("Room").storage("sqlite"),
      exports::durable_object("Counter").renamed_to("Room"),
  ])
  ```

- **Deleting the class.** Take the type out of the code and the binding out of `cloudflare.rs`, and declare the class
  deleted. **The deploy deletes every object of the class with its data, and this cannot be undone.**

  ```rust
  .exports([exports::durable_object("Counter").deleted()])
  ```

Once a rename or a deletion is done, the next deploy says that its entry has no effect any more and can be taken out of
`cloudflare.rs`. A class that exists at Cloudflare and is in neither the code nor `cloudflare.rs` stops the deploy
(Cloudflare refuses the upload, and nothing is changed): the deploy names the class and the two lines to choose from.

This sample is not deployed as a demo. Its deploy and its flow were run against Cloudflare by hand (2026-12-11): the
first deploy created the class, 20 forms sent at once were all counted, and the number was still there after a second
deploy of the same declaration. CI checks the deploy against a mock of Cloudflare's API
(`crates/hermet-cli/tests/deploy_mock.rs`), which answers as Cloudflare answered the same declarations that day.
