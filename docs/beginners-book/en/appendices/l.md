## Appendix L — Working with AI and hermet agents

“Please change the Book of the Month to *Introduction to Cloudflare* by Hanako Suzuki.”

If you said that to someone who’d been building the bookstore with you, which file would they open? Someone who worked through Chapter 39 with you would probably think of `title` and `author` in `src/pages/home.rs`. Someone helping for the first time might start in `home.html`, where the heading is.

An AI assistant may also need a little help finding the right file. In this appendix, an **AI coding agent** is an AI tool that reads project files and helps you make and test changes. We’ll call it an “agent” for short. How much it can read and what it can do on its own depend on the tool you choose and how you set it up.

### A quick guide when you’re unsure

| What you want to do | Where to start | What to look for |
|---|---|---|
| Show the agent how to write a Hermet site | Read the site’s `AGENTS.md` together. | Do the instructions match the version you use? |
| Get help on a site with no Hermet instructions | Display the current notes with `hermet agents`. | Did you pass them along without losing existing guidelines? |
| Find out where to make a change | Ask the agent to trace where a value comes from first. | Does it name real functions and files? |
| Ask for a small change | Pair the outcome you want with what you want left alone. | Which lines differ before and after? |
| Understand an error | Give the agent the action that led to it and the first error. | Does the explanation of the cause lead to a way to check the fix? |
| Follow up on “It works” | Ask which commands it ran, in which mode, and what it saw. | Which parts did it actually run? What hasn’t it seen yet? |

### Display the notes with hermet agents

When we created a site with `hermet new`, there was an `AGENTS.md` alongside `Cargo.toml`. It contains the guidance you’d want someone helping with a Hermet site to know. It’s plain Markdown, so we can read it in our editors too.

Run these two lines in a terminal where you can use the Hermet CLI.

```sh
hermet --version
hermet agents
```

The first line checks the version of the CLI you can run right now. The second displays the notes in English. In the version we use in this book, they begin with these two lines.

```text
<!-- hermet agents, 0.12.0 -->
# Notes for AI coding agents
```

The `hermet agents` command writes the notes to **standard output**, the destination a command uses for its normal results. With the two lines above, that’s your terminal. The command doesn’t start an AI tool, send code anywhere, or rewrite files.

### Where in the notes should you look?

Pick a heading that fits what you’re doing.

| Heading in the notes | What it means for our bookstore |
|---|---|
| `How a site is written` | Which functions handle which pages, where to find the HTML, and where to put anything we can’t share |
| `Commands` | What you can check locally and how to run the site |
| `Before you write something these notes do not cover` | Which sources to read first when a feature is missing from the short notes |

There’s one sentence here I’d especially like people with experience in other kinds of web development to read. It’s the one about how a page’s `load` can’t receive the individual visitor’s session.

Ask someone only to “put the name at the top right” and they might try to read the name in the function that builds the page and put it straight into a heading. Imagine handing Suzuki the HTML with Tanaka’s name in it. Who’s going to read this page? What can we reuse for everyone? That’s why it helps to explain the bookstore’s rules first.

#### Choose what to read next

Under the third heading, `the whole guide` refers to `llms-full.txt`, the official introductory guide collected into one Markdown document. If your environment allows access to external material, the agent can read it as a whole. Remember that the published guide may cover a different version from the one your local bookstore uses.

To investigate at the same commit as this book, look in your local `bookshop/hermet`. It contains the chapters the guide is built from. You can pick just one from `website/src/components/guide/chapters` to suit your question.

| What you want help with | Guide source file | Where to compare in the bookstore |
|---|---|---|
| Fix the heading for the Book of the Month | `pages.html` | How the type in `src/pages/home.rs` matches the HTML |
| Show stars only to the owner of the shelf | `server.html` | `mine` in `src/pages/shelf.rs` |
| Let only members use a form | `members.html` and `forms.html` | The `.only_for` on the submission destination in `src/manifest.rs` |

For the fine print, go back to `hermet/README.md` and `hermet/examples` at the same version. When you say “I’m having trouble with the shelf,” for instance, tell the agent which example you’re working on. There’s no `shelf.rs` in `publication`. We built the shelf in `signin`.

### Where should the notes go?

First, look at the top-level folder of the site you want help with. If you’ve been following along with the bookstore exercises, you’ll have several sites sitting side by side on your computer.

```text
bookshop/
├── hermet/                   Tools and documentation used in the book
├── publication/
│   ├── AGENTS.md             Notes for work on the Book of the Month
│   └── src/pages/home.rs
└── arrivals/
    ├── AGENTS.md             Notes for work on the arrivals board
    └── src/arrival.rs
```

Figure L-1  Same filename, different locations depending on the site you’re working on

The `arrivals` in the diagram is the arrivals board that received notices from the warehouse in Chapter 32. Remember how `src/arrival.rs` drops the final `s` from the folder name? The expected arrivals page in Chapter 23, `src/pages/arrivals.rs` in `dashboard`, has a similar name and belongs to a different site. Use the folder name to tell the agent which chapter you have in mind.

For a site created with `hermet new`, open the existing `AGENTS.md` first. If you already see `# Notes for AI coding agents`, there’s no need to add the same notes again. That’s the case for `publication` in Figure L-1.

#### Create a file or add to one you have

Here are two options for a site without the Hermet notes. Check which file your tool reads, then choose just the one that fits.

To create a new `AGENTS.md`, first make sure there’s no file by that name in the root folder of the site where you’re working. If a file already exists, `>` erases its contents and writes it anew. Don’t use it on a file that holds your store’s own guidelines.

```sh
hermet agents > AGENTS.md
```

Perhaps you’ve already put the bookstore’s guidelines in a file with another name, such as `CLAUDE.md`, and you’d like to add the Hermet notes to it. Read the existing text, put a blank line at the end, and save. With `>>`, you keep the text that’s there and add to the end.

```sh
hermet agents >> CLAUDE.md
```

Once is enough. Every time you use `>>`, you append another copy. Open the saved file and make sure the opening `<!-- hermet agents, 0.12.0 -->` is on a line of its own below your original guidelines. If you paste the text in an editor, keep both the opening and closing markers.

Which files an agent reads automatically varies from tool to tool. If you’ve put `AGENTS.md` in place and you’re unsure whether the agent read it, include a line in your first request. “Read `bookshop/publication/AGENTS.md` and tell me which parts apply to this change.” If the agent can’t read files directly, give it just the excerpts it needs.

### Add your store’s own guidelines

Switch from the formatted preview of `AGENTS.md` to an editor that shows you the source text. At the very beginning there’s the `<!-- hermet agents, 0.12.0 -->` we just saw. At the bottom there’s another long line beginning with `<!-- end of hermet agents, sha256`.

The text between those two HTML comments came from the CLI. The SHA-256 hash at the end lets the CLI check whether anyone has changed the text between the markers since then.

Keep the closing line and write your store’s guidelines below it. For work on the Book of the Month, you might write something like this.

```md
## Working on Hidamari Books

- We choose the Book of the Month in src/pages/home.rs.
- Check that the heading, author paragraph, and JSON-LD refer to the same book.
- Run checks locally only. Don’t publish or send anything externally.
- Report what you ran separately from what you haven’t checked yet.
```

Keep guidelines here that you’ll use over and over at the store. “This month I’d like to switch to *Introduction to Cloudflare*” belongs in the request for that particular change. Next month you’d have an old instruction sitting right beside a new request.

#### Sidebar — When the notes don’t update

In this version, `hermet update` can update the Hermet notes in your site along with the dependencies. If the text between the markers is untouched, it’s eligible for replacement with the notes for that version. Your store’s guidelines outside the markers stay where they are. If you’ve edited the text inside, the command tells you where and keeps your edits.

There’s one more thing to watch for on sites created with `--hermet-path` as we did in this book. As we saw in Appendix G, that way of referring to the dependency stops the update itself. Seeing a particular version of the notes from `hermet agents` doesn’t tell you the Hermet version in use on the site has changed to match it.

We also checked locally how to keep the original text. We created a test site with an ordinary `hermet new` and added one line of store guidelines below the closing marker. Running `hermet update --plan` gave us `Nothing to change.` Then, in a separate copy, we changed a sentence between the markers.

This time the same command said `Notes for AI coding agents kept as they are`. It also gave the reason, `their text was changed since hermet wrote it`. Now we know our edited text stays in place. Both times we used the same CLI version and only inspected the planned changes.

### Start with a question that leaves the files alone

For the first request, ask the agent just to find the places you might need to change.

```text
I’m getting ready to change the Book of the Month in publication from
Chapter 39. Read AGENTS.md and the project files.

Where do the current title and author come from, and where do they appear?
Trace them all the way to the data we give search engines. Name the files
and the values at each step. Don’t change anything yet.
```

If the answer comes back “Let’s edit the heading in `home.html`,” ask where the `title` in `<h1>{title}</h1>` comes from. Change just the heading to “Introduction to Cloudflare” and you might leave the old book’s title on the browser tab and in the JSON-LD.

Here’s the trail through our local `publication`.

| What you want to find | Where to check |
|---|---|
| The function for `/` | `home::load` in `src/manifest.rs` |
| Where we choose the book | `title` and `author` in `src/pages/home.rs` |
| What else we prepare | `details` in the same function. It uses both values to make JSON-LD. |
| Where everything appears | The tab title, heading, author paragraph, and `{details}` in `src/pages/home.html` |

Can you get to the same places on your own computer? That tells you more than the length of the answer. If the agent explains everything in detail and you can’t find a function it named, go back and check which site and which version it read.

### Say what to change and what to keep

Here’s how you might ask for the actual change. If you’d like to keep the end of Chapter 39 as it stands on your computer, it’s fine to just read the request.

```text
Please change the Book of the Month to Introduction to Cloudflare by
Hanako Suzuki. Make the tab, heading, author credit, and JSON-LD all
refer to the same book. Read and write only in the practice copy of
publication I’ve prepared. Leave the store description, page URLs,
and deployment settings alone.

Review the changes locally, run the checks, and build the site.
If you can, use a browser to go from / to /about and back.
Don’t publish, send anything externally, or operate on any account.
In your report, separate the files you changed, what you verified,
and what you haven’t checked.
```

We tried the change in a local copy of the Chapter 39 site. The only edits were these two lines in `load` in `src/pages/home.rs`.

```rust
    let title = "Introduction to Cloudflare";
    let author = "Hanako Suzuki";
```

Both `hermet check` and `hermet check --full` passed. After `hermet build`, so did `hermet check-public`. Still, we could have misspelled the author’s name and passed every check so far. The types and syntax would have been fine.

So we also read the heading and author in the finished `.hermet/public/index.html` and both names in the JSON-LD. In a browser, we went to “About the store” and back to “Book of the Month.” If the person doing the work were reporting back to the store, the results could look like this.

| Item | What to tell the bookstore |
|---|---|
| File changed | `src/pages/home.rs`, the two lines for title and author |
| On screen | *Introduction to Cloudflare* on the tab and in the heading, Hanako Suzuki in the author credit |
| Behind the scenes | The book name and author name in the JSON-LD have those same two values. |
| Kept in place | The store description, both links, and canonical URLs. We could go from `/` to `/about` and back. |
| Still unchecked | How it looks at the deployment destination and in search results. The new page exists only on the local computer. |

These are the results we got when we checked the example change. Different agents may take different steps in a different order. When a tool isn’t available, ask the agent to tell you exactly how far it got.

### Choose what to share when asking about an error

About to send the whole screen along with a question about an error? Think back to the one-time code exercise. Inside `.hermet` we still had a complete copy of a message we’d received locally. Sharing everything in the same folder as the program could give someone more than you intended.

| Useful details to share | What to leave out |
|---|---|
| The CLI version, site and mode you were working in, and action that failed | A whole terminal screen or configuration you haven’t checked first |
| The first error message and a short excerpt from the relevant file | API tokens, the contents of `.dev.vars`, cookies, and one-time codes sent to members |
| An example you can reproduce with made-up names and numbers | Real customer email addresses, orders, or reservation records |

With a tool that can read files directly, you also get to choose which folder you give it to work in. For a bookstore exercise, the practice folder and fictional information are enough.

### Finish with a sentence of your own

“We’ve changed the Book of the Month. The heading and the JSON-LD both use the title we set in one place.”

Could you say that while pointing to the actual files? Next month, when someone asks you to change the Book of the Month again, you’ll know both where to start and where to look afterward.
