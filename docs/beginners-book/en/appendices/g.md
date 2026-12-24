## Appendix G — Hermet CLI commands

To check one row of book data in the store running on your computer, use `hermet dev d1`. You’ll also see `d1` in `hermet d1 migrate`. That command works with the database on Cloudflare.

This list covers Hermet 0.14.0. These two lines tell you which version you have and which options it supports.

```sh
hermet --version
hermet --help
```

### Find a command by task

| What do you want to do? | Command to look for | What it works with |
|---|---|---|
| Check the version | `hermet --version` or `hermet -V` | Your local CLI |
| See the available commands and options | `hermet --help` | Your local CLI |
| Create a site | `hermet new` | A new folder or the current folder (`.`) |
| Read the Hermet instructions for AI assistants | `hermet agents` | Output in the terminal |
| Review the version of Hermet your site uses | `hermet update` | Local dependencies and instructions for AI assistants |
| Check the settings and how you’ve written the site | `hermet check` | Your local site |
| Run predeployment checks only | `hermet check --deploy` | Local settings. Leaves the deployment destination unchanged. |
| Check the files you’ve built for publication | `hermet check-public` | The local folder of public files |
| Build the files to publish | `hermet build` | Local build output |
| Run the site on your computer | `hermet dev` | Local server |
| Inspect the running site’s records | `hermet dev d1`, `hermet dev kv`, `hermet dev r2` | Local storage |
| Trigger a scheduled task once | `hermet dev cron` | A local scheduled task |
| Send one item to a queue | `hermet dev queue` | A local consumer |
| Publish or update a Worker | `hermet deploy` | Cloudflare |
| Set a secret on a Worker | `hermet secret put` | Cloudflare |
| See pending D1 changes or apply them | `hermet d1 migrate` | Cloudflare |

Use the table to find a command by name. Some commands need more information. For instance, `hermet new` takes a folder name or `.`. There’s no reason to run the whole list in order. In particular, leave the last three rows alone until you know exactly where you’re deploying.

### Choose a working folder and a mode

In the book we first used `cd` to move into the site we wanted. Use `pwd` to check whose `cloudflare.rs` you’re about to read. When you have a row of practice stores with similar names, that’s the quickest way to catch a mix-up.

| Option | How to read it |
|---|---|
| `--dir` followed by a folder | Use the site in that folder. Available with commands including `check`, `build`, `dev` and its subcommands, `update`, and the three commands that work with the deployment destination. |
| `--mode` followed by a name | Choose a mode defined in the site’s `cloudflare.rs`. You can also write `--env`. |
| `--hermet-path` followed by a folder | When using `new`, point the dependency at a local copy of the Hermet repository. |

In this book, the `hermet` folder and the sites from the individual chapters sit side by side inside `bookshop` (Figure L-1 in Appendix L). Here’s how to check `publication` from Chapter 39 while you’re one level up in `bookshop`.

```sh
hermet check --dir publication
```

If you leave off `--mode`, commands such as `build` and `dev` use `default`. The table below shows how `check` differs. Some sites have no mode named `local`. We used `--mode local` with `login` in Chapter 25 because we’d set up a configuration by that name for that store.

Naming a mode `local` won’t restrict a command to your computer. Look at the word before the mode name. Whether you wrote `dev` or `deploy` is what determines which operation you’re about to perform.

### Create a site and check versions

| Command | What happens? |
|---|---|
| `hermet new --help` | List the templates available in your installed CLI. |
| `hermet new .` | Create a one-page site in the current folder. The folder name becomes the project name. A conflicting output path stops creation before writing begins. |
| `hermet new notes --template docs` | Make a documentation site from Markdown in `notes/content/`. You can edit the generated project like any other site. |
| `hermet new publication --hermet-path ./hermet` | Run this inside `bookshop` to create a site that refers to the neighboring `hermet` folder. If a folder with the same name already exists, you see `already exists` and the command stops without creating anything. |
| `hermet agents` | Displays the guidance this version of the CLI puts in a new site’s `AGENTS.md`. Leaves existing files alone. |
| `hermet update --plan` | Shows what would change to bring the site in line with this CLI version. You can also use `--dry-run`. Nothing is written. |
| `hermet update` | If the project layout supports it, updates the dependency specifications and applicable instructions for AI assistants on your computer. |

The versions of `workerd` and `worker-build` in the two lines below the Hermet version in `hermet --version` are the versions the CLI specifies for use. If you’ve configured separate executables, the command doesn’t run those executables to find out their versions.

The reference point for `hermet update` is the CLI you’re running. The CLI itself stays at its current version. The command targets the dependency specifications that `new` normally writes. For sites such as ours that point to a local folder with `--hermet-path`, it stops because it can’t update that specification as it stands. In your site’s Rust code, it changes only the name of the entrypoint in `src/lib.rs`, from `Renderer` to `SharedRenderer`.

### Choose between checking and building

| Command | What it checks |
|---|---|
| `hermet check` | Evaluates each mode in `cloudflare.rs` and uses `default` for site-wide checks such as templates. Stops short of compiling the site’s Rust code. |
| `hermet check --full` | Adds `cargo build` for the site’s Rust code. Of these two checks, only this one will catch a misspelled template placeholder such as `{mesage}` (3-7, Appendix J). |
| `hermet check --deploy` | Includes the settings required for deployment. Makes no changes at the destination. |
| `hermet check --mode local` | On a site with a `local` mode, selects that mode alone. Includes deployment checks. |
| `hermet check --full --mode local` | Adds the Rust checks for the selected mode. |
| `hermet check --format json` | Returns the results as JSON that another program can read. |
| `hermet build` | Runs deployment checks and builds in the selected mode, leaving a record in `.hermet/build-record.json`. Nothing is published to Cloudflare. |
| `hermet check-public` | By default, checks the finished `.hermet/public` folder, including HTML, CSP, referenced files, and `_headers`. |

To have `check-public` look in another folder, put the folder directly after the command. You’re pointing at the public files themselves. With `--dir` you’d be choosing a different project.

Even if the output of `check` says `including the hermet deploy checks`, all you’ve done so far is check. And a successful `build` still leaves questions to test, such as what happens when you submit a form and whether two people’s sessions stay separate.

#### Read the results of a check in JSON

Even within `publication`, where to look depends on whether you want to check deployment settings or Rust types. Run this command inside `publication`.

```sh
hermet check --mode default --format json
```

| Field | How to read it |
|---|---|
| `env` | The selected mode, `"default"` here |
| `deploy` | Whether deployment checks were included. Even `true` doesn’t mean you deployed. |
| `cargo_check` | The result of the Wasm debug build. The JSON key is still `cargo_check`. This example omits `--full`, so the value is `null`. |
| `errors`, `warnings` | Counts of errors and warnings. Even when `ok` is `true`, you may still have warnings. |
| `diagnostics` | Individual findings. Look at `code` and `message` for the kind of issue and the reason. |

On a new setup you may see `tool.worker_build_pending`. In our local example, `errors` was 0 and `warnings` was 1. It’s advance notice that the `worker-build` tool needed for the build isn’t ready yet. The first build may need network access to fetch tools.

### Start the local server

Run `hermet dev` to build the site and start the local server. Look for the URL after `Ready:` in the window where you started it. Usually it’s `http://127.0.0.1:8787`. Press `Ctrl + C` in that window to stop it.

| Option to add to `dev` | When to use it and what to watch for |
|---|---|
| `--port` and a number | Listen on a different port. Match the URL you give the browser or curl to that port. If `hermet dev` is already running for the same site in the same mode, changing the number still gives you `already running for mode` and the command stops (2-8). |
| `--no-watch` | Stop automatic builds when you save. |
| `--watch` and a path | Watch an extra location for changes alongside the usual ones. You can specify several. |
| `--no-build` | Start with an existing build. This also turns off watching for changes. |
| `--fresh` | Clear local storage for this mode at startup. Leave this off if you want to keep your local members or books. |
| `--allow-host` and a hostname | Accept an additional hostname when opening the site locally. Public DNS settings stay as they are. |
| `--access-email` and an email address | Open pages, forms and APIs that have `cloudflare_access` as that person. This is a local stand-in for Cloudflare Access; without it they answer `403`. The bookstore in this book doesn’t use it. |

During an automatic build, there’s a stretch of time when you may still see the old page. If the build fails, the terminal shows a line starting with `Failed:` and the message `The version from before is still served`. The browser keeps getting the last successful version (3-7). An unchanged screen doesn’t tell you whether the build accepted your edits. If the words you saved are missing, look for the change notification and a new `Ready:` after it, then reload.

#### It’s running, but something has changed

| Symptom | Where to check |
|---|---|
| The site can’t read a local secret. | Look at `.dev.vars` in the site’s root folder. Write one `NAME=value` per line. Match `NAME` to the name the program looks for. |
| Yesterday’s D1, KV, or R2 data is missing. | Check `Storage:` at startup and the mode name. For `default`, look in `.hermet/dev/default/state`. For `local`, look in `.hermet/dev/local/state`. |
| The server starts, but I get a `403` with another hostname. | Try the URL after `Ready:` first. The default hosts are `localhost`, `127.0.0.1`, and `[::1]`. For an alias you chose deliberately, give `--allow-host` just the hostname. |
| The scheduled time has passed and nothing has run. | `dev` doesn’t automatically run tasks on schedule. Use `dev cron` below to try one run. |
| Startup says `port 8787 on 127.0.0.1 is in use`. | Look for `Ready:` for the same site in another terminal. If you find it, open that URL. Change the number with `--port` only if another program is using the port (2-8). |

The login example makes the storage difference easy to see. If you’re picking up `login` where Chapter 25 left off, you used `--mode local` both to start the server and to check counts in the other terminal. The practice key for this example is in `fn local` in `cloudflare.rs`. If you use a `.dev.vars` file, as in Chapter 32, put it at the root of the site. Keep it out of the individual modes’ `state` folders.

Adding `--fresh` recreates that mode’s folder under `.hermet/dev/`. You lose both the local data and the record of email received in that mode. If all you want to see is a change on screen, first see whether a reload or a normal startup will do.

### Work with a running site from a second window

Use the next five commands while `hermet dev` is running for the same site in the same mode. The examples in the table come from sites in different chapters. If you try them all in succession in the same window, the names won’t line up.

| Where? | Example from the book | What does it do? |
|---|---|---|
| 18-6, table of books | `hermet dev d1 DB "SELECT id, title, author, price_yen FROM books WHERE id = 1"` | Reads book 1. |
| 21-3, notice | `hermet dev kv NOTICES get banner` | Reads a value from local KV. |
| Chapter 22, covers | `hermet dev r2 COVERS list --prefix shared/` | Lists keys starting with `shared/`. |
| 25-8, login | `hermet dev cron --mode local` | Triggers a scheduled task once. In this bookstore it clears out expired requests. |
| 29-4, print desk | `hermet dev queue RUN '{"ticket":7}'` | Passes one practice item to the consumer `RUN` and waits for the result. |

Some of these just let you look at what’s there. Others actually change local records. Even for local changes, check which site you have open and what you’re trying to do so you don’t lose records you’ll need in a later chapter.

| Command | What follows it and common options |
|---|---|
| `dev d1` | A binding name followed by SQL. Supply a file with `--file` to run its statements together. If they fail, the changes from that file are rolled back. |
| `dev kv` | A binding name followed by `get`, `put`, `list`, or `delete`. For `put`, supply a key and value, or a key and a file with `--path`. You can specify a lifetime in seconds with `--ttl`. |
| `dev r2` | A binding name followed by `get`, `put`, `list`, or `delete`. For `put`, supply a key and a file with `--path`. Add the type with `--content-type` if needed. |
| `dev cron` | If several schedules are configured, use `--cron` to select the cron expression to use. |
| `dev queue` | The consumer name from the configuration and JSON representing the single item to send. |

For both `kv` and `r2`, give `get` and `delete` one key. Use `list` as it stands or add `--prefix` to narrow the results by their first characters. The `get` command doesn’t add a newline after the value. For files such as images, have a destination ready as in Chapter 22 so you don’t fill the screen with output.

### Commands that work with Cloudflare

These commands work with your deployment destination and require a Cloudflare API token in the environment variable `CLOUDFLARE_API_TOKEN`. The book uses fictional settings and reviews the commands here without running them.

The CLI chooses the target account ID in this order. The first match wins.

1. The ID specified in `Config::account_id` for the selected mode in `cloudflare.rs`.
2. The value of the environment variable `CLOUDFLARE_ACCOUNT_ID`.
3. Only if neither is set, the CLI looks up the accounts the token can access. If there’s exactly one, it uses that account. It stops if there are none, there’s more than one, or it can’t retrieve the list.

If you changed the environment variable and the destination stayed the same, revisit the first setting. Also watch for a mix-up between the local values you put in `.dev.vars` and the environment variables used to run the CLI against the deployment destination.

| Command | What it does at the destination | What’s easy to miss |
|---|---|---|
| `hermet deploy` | Deploys the Worker and public files for the selected mode. | Depending on the configuration, changes can extend to custom domains and to creating, renaming, or deleting stateful classes. If the command stops partway through, earlier changes may already have taken effect. |
| `hermet secret put` | Sets a secret under the given name on a Worker you’ve already deployed. | Keep the secret value off the command line when you supply the name. |
| `hermet session-key add` / `hermet session-key remove <number>` | Adds or retires a Worker session signing key. | Adding a key preserves existing sessions. Removing an older key ends sessions signed with it. Run deploys and key changes for a Worker one at a time. |
| `hermet d1 migrate` | Applies outstanding changes in numerical order at the database identified by the binding. | It works with an existing D1 database. Creating the database itself is a separate job. |

The `secret put` command reads the value from **standard input**, the channel a running program uses to receive input. Keep the secret value out of command arguments and records of your work.

With `deploy`, the `--no-build` option publishes an existing build. It checks that the mode, settings, Worker, and public files agree with the earlier build record. Unlike `dev --no-build`, this is still a deployment.

#### Options for D1 changes

| Option to add to `d1 migrate` | What it does |
|---|---|
| `--from` and a folder | Reads from the given location in place of the usual folder named after the binding under `db/migrations/`. |
| `--plan` or `--dry-run` | Checks the target and outstanding files. It contacts the deployment destination even though it makes no writes to D1. |
| `--check` | If files are still waiting to be applied, returns a result you can use to stop the next step. |
| `--mark-applied` | Records that the same SQL was already applied by another means, without running it again. Checks details such as table structure, but doesn’t compare the contents of every row. |

You can’t use `--mark-applied` to skip over a failed change and carry on. You can combine it with `--plan` to see what would happen. You can’t combine it with `--check`.

### Read the exit code

An **exit code** is the number a command returns to its caller when it finishes. You can use it to decide whether to move on after a check.

| Number returned by this CLI version | How to read it |
|---|---|
| `0` | The command finished successfully. |
| `1` | Something went wrong. For `d1 migrate --check`, this also covers changes still waiting to be applied. |
| `2` | There may be a problem with the arguments you supplied. Check how you wrote the command first. |

Even when you’re “just looking” with `--plan`, where the CLI looks depends on the command you put it on. If you’re unsure, go back to the first table. Check what you’ll be working with first — local files, a running site, or the deployment destination.
