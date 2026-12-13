## Chapter 40 review — A bookmark that still works tomorrow

It started with a request for one more pickup location. All we added to the table was a single column called `pickup`. On the morning Aki asked, you could almost believe the job would be done as soon as you’d typed one line in your editor.

The real discoveries came just before we used that line and just after.

Before we used it, we put Tanaka’s row in place and checked that we couldn’t read the new column yet. Afterward we could register Suzuki the same way we always had. With those two people in the picture we could work out which change to make first and when to make it.

In the sections that followed, we recorded our changes, wrote down how to automate checks, and separated the records we’d read when something went wrong from the figures we’d watch for increases. Finally we decided what to compare when upgrading our tools. In every section we went only as far as checking things on our computers in `local`. We never sent a release to the store in `default`.

### For the next person to open the store

You add one last table to the handoff notes you’ve been keeping since Section 40-2. It’s a page the person covering for you next week can read and show to Aki.

| What someone might ask tomorrow | Today’s notes |
|---|---|
| What changed? | We added a column to the members table that lets us leave the pickup location blank. |
| What happened to the existing member? | The number stayed the same. We could record `desk` just for Tanaka, the person we asked. |
| Does the old registration still work? | After adding the column we could register Suzuki with just an address and the time of joining. |
| What would it take to recreate this? | The store’s commit, the Hermet commit it used, the CLI version, and the selected mode. Prepare practice data separately. |
| Where do the checks run? | The GitHub Actions job specifies `HERMET_MODE=local cargo test --locked --lib`. Install the same version of `hermet` in any job that uses the CLI. |
| What if someone gets “Not found”? | Check when it happened and at which URL. Note both Japan time and UTC. Look at the physical bookmark and the status code, too. |
| What if the numbers go up? | Look separately at requests, processing time, and amounts read and written. A `HIT` still counts as a request. |
| What about upgrading? | Note which of the four steps you’ve reached. Compare against the results of the four local commands and three requests. |
| What’s left to do? | Build the pickup selector, set up the store’s configuration, and run checks where the site will actually be served. Decide how to honor preferences already accepted if we roll back. |

One of the best things about this handoff is that the last row has something in it. If there’s no screen for choosing a location yet, we won’t tell customers “You can choose now.” The next person knows where to pick up the work.

### Check your understanding

1. The check passed in `local`. In `default` it stopped at a missing sender setting. How much have you verified about the destination for the members table?
2. The `SELECT` before we added the column failed. Afterward we got a row containing `null`. What’s the difference between those results?
3. You’ve retrieved four SQL files from Git history. Can you now read which pickup location Tanaka chose?
4. Both tests passed. Have you verified that the URL printed on a bookmark will get someone to the members’ page?
5. We split the work of checking and deploying into two jobs. Why does the second runner need some of the same things we prepared on the first?
6. We had 12 million billable requests in a month. If all we could do was halve CPU time, which costs in this chapter’s estimate would remain?
7. You chose `Cache::Ttl` with a one-day lifetime for a page describing a book. You redeploy at noon. What happens if the first request after that comes in the evening?
8. When you go back to yesterday’s program, should you always restore the members table to yesterday morning, too?

### Answers and explanations

#### 1. Only as far as the check got

We could check the settings for local use. In `default`, some checks had to be skipped because required settings couldn’t be established. We still haven’t verified that the D1 ID for the live store leads to the members table we intended.

#### 2. A failed read and a blank field

The first time, the database couldn’t find a column by that name. The second time we could read one person’s row from a table that had the column. That person had no value there yet.

#### 3. How to make a table and what’s in it

No. The four files let you make a table with the same structure. Who gave us a preference is recorded in the database once it’s in use. That’s why we added Tanaka’s `desk` to the handoff notes in Section 40-4.

#### 4. What the tests covered

The two tests checked email content and setup SQL. Trying the actual URL gives you a chance to catch things like the one-letter difference between `/accounts` and `/account`.

#### 5. The second workspace

Each job starts fresh on a separate runner. The second compares the build record it received with the store’s settings and the files to publish. It needs the same store commit, the same version of `hermet`, the same `--mode`, and the same values for environment variables read by `require_env`. A mismatch during verification stops the job before deployment.

#### 6. The US$0.60 that’s still there

At 18 million milliseconds, CPU time is within the allowance. Requests are still 2 million over, which costs US$0.60. With the US$5 minimum and leaving out other costs, that’s US$5.60. More cache hits won’t bring down the charge for those requests.

#### 7. The first request after a deployment

The Renderer cache starts empty after deployment. Even though a day hasn’t passed, the first request after deployment assembles the description again. The exception is a page you’ve explicitly kept with `.keep_across_deploys(version)`.

#### 8. Programs and records

There may have been perfectly good changes since yesterday morning. A rollback takes the Worker back to an earlier version and leaves D1 and KV contents in place. First check whether the old program can use today’s records. Even if the records themselves need restoring, decide first how to handle the work that came in during the interval.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 40-1 | Production environment | Where the site runs for actual customers |
| 40-1 | Development environment | Where you try out changes |
| 40-2 | `.mode()` | A method that adds another group of settings you can select by name |
| 40-2 | `require_env` | A method that reads a required environment variable and returns an error if it’s missing |
| 40-3 | `ALTER TABLE` | SQL for changing the structure of an existing table |
| 40-3 | `ADD COLUMN` | An instruction to add a column |
| 40-3 | `hermet d1 migrate` | A command that applies changes to remote D1 one file at a time, recording each change with it |
| 40-4 | `git commit` | A command that records selected changes in the history with a message |
| 40-4 | Branch | A line of development in Git |
| 40-5 | GitHub Actions | A GitHub feature that can carry out a series of jobs you specify |
| 40-5 | Workflow | A description of when to run work and in what order |
| 40-5 | YAML | A file format that pairs names and values and uses indentation to show nesting |
| 40-5 | Job | A unit of work that runs independently within a workflow |
| 40-5 | Runner | A computer provided to run a job |
| 40-6 | Log | A record of activity kept for later reading |
| 40-6 | Workers Logs | A way to collect and inspect Worker activity for up to seven days |
| 40-6 | `Worker::observability` | A way to pass logging settings to the deployed Worker |
| 40-6 | Sampling | Selecting a fraction of events to record |
| 40-7 | `rows_read` | Here, the number of rows read by a D1 operation |
| 40-7 | `Cache::Ttl` | Use a cached copy for a set time. Normally starts empty after deployment. |
| 40-7 | `Limit::exact` | Use D1 to enforce an exact limit over a period |
| 40-8 | `hermet update` | A command that brings dependencies into line with what the current CLI writes |
| 40-8 | Git tag | A name for a point in history that can later be moved |
| 40-8 | Rollback | Returning to a previous version |

### At the end of Volume 3

Back in Chapter 29, at the start of this volume, Aki asked the little printer by the register to print some reading group notices. We began by separating the moment you can say “We’ve received your request” from the moment you can say “It’s ready.” We’ve spent this volume turning a site into a service and learning how to keep it running. Let’s retrace the three stages we set out in Section 29-1.

In Chapters 29 through 33 we explored some more advanced Cloudflare features. We put time-consuming work on a queue to handle later and built a counter that could keep every press even when several people pressed at once. We delivered reading group messages as people spoke and checked signatures before accepting notifications from another service. We made a saved guide readable even when the connection went down. In every chapter we asked what would happen if work arrived twice or a connection broke halfway through. A service people depend on needs to handle more than the day everything works the first time.

Chapters 34 through 36 were our capstone projects. We built a small online bookstore, a site where people could contribute articles together, and an online dictionary. In Chapter 34 we put the three questions from Chapter 1 to the test again as we finished the bookstore. On the community site we separated writing from reviewing. For the dictionary we made choices about when to create pages and how long readers would wait to start reading. Each project gave us practice combining familiar pieces in one site.

In Chapters 37 through 40 we thought about what happens after publication. Tests let us repeat the same checks as often as we wanted. In the security chapter we checked what we could hand to whom and where to keep secrets. We chose a custom domain to give customers an address they could remember. In this chapter we worked out the order for changing a program and its tables while keeping that address.

Running a service means coming back to four concerns over and over. We saw load in the counter people pressed at the same time and in the numbers behind a rising bill. We faced failures when we retried work and when we hunted through logs for a single letter. We handled changes by choosing when to add a column and planning four steps for a version upgrade. And we practiced everyday operations with handoff notes and checks that could run without someone at the keyboard. We followed each as far as we could on our own machines.

#### Before you decide to go live

Everything we checked in this volume used a store running locally with `--mode local` and fictional members. We never deployed to Cloudflare in this chapter, either. At the start of Chapter 29 we asked you to read Chapters 38 and 40 before deciding whether to go live. Now that we’re here, let’s revisit what we said in Chapter 28 about a site that handles real customers’ addresses and records.

At the top of the README, the developers describe the version of Hermet we’ve used as an early prototype. The way it works will continue to change. Hermet hasn’t undergone an independent security audit. The README describes the protections Hermet offers and Hermet’s own tests check them. That’s as far as the evidence goes. The README asks you to review Hermet yourself before using it in production.

Hermet’s assurances also have a limited scope. Choosing which rows to give to which person, as we did with `WHERE member_id = ?1` in Chapter 28, is the store program’s responsibility. Hermet’s checks and tests don’t verify that we made the right choice. SECURITY.md, which explains where to report vulnerabilities, also puts a site’s own code outside its scope. The same goes for the local substitutes in `hermet dev` being less strict than the real services on Cloudflare.

We’ve learned two more things in this volume. Fixes go only into the latest tagged version. They won’t reach the commit we pinned for this book. After publication, upgrading and checking again will be ongoing work. And our descriptions of Cloudflare pricing and logs reflect the documentation on the dates we checked it. Read the current documentation again when you’re ready to publish.

What you can do now is check locally with fictional members that their records stay separate and that your planned order of changes works. Keep that scope in mind when deciding whether to open a site that takes responsibility for real members’ information.

### The first line you tried to send

At the beginning of Chapter 1, you double-clicked an `index.html` you’d written yourself. The heading and photo appeared just as you’d hoped. You wondered what would happen if you sent a friend the text from the address bar.

```text
file:///Users/you/my-page/index.html
```

That line didn’t open your page for your friend. It pointed to a place on your own computer.

Next you asked Tanaka to send you the address of a page at Hidamari Books and forwarded it to your friend.

```text
https://hidamari.example/books/1
```

This time your friend could open *Rust for Beginners*, too. The title, cover, and price all matched Tanaka’s screen. Only the upper right corner differed. Tanaka saw “Hello, Tanaka” and “Cart (2).” Your friend saw an invitation to sign in.

To put that difference into words we asked three questions in Chapter 1. **Sharing** — Is this information the same for everyone? **Personalization** — Does this information vary from one person to the next? **In the browser** — Can the browser handle this entirely on its own? The title and price got a yes for sharing, so they went into the shared HTML. The greeting and cart count were personal, so we prepared them for each visitor in Server Islands. The browser could handle the plus button on its own, so we gave it to a Client Island.

The bookmark in this chapter followed the same pattern. The printed `/account` is one line we can hand to anyone. The sign-in screen it leads to is the same page for everyone. Beyond that, the pickup preference we show Tanaka belongs to Tanaka alone. Forty chapters later we still have just three questions. What’s grown is the set of tools we have to check our answers and the work we do to keep those answers true.

So what’s in the `index.html` on your computer?

Pick one thing in it that you’d like to show someone. Could it be the same for everyone who visits? Is there anything beside it that you’d want to send only to that person, or keep entirely to yourself? Is there a decision the page can make on the spot without sending anything anywhere? Put those three answers on paper and you’ve already started building your next small site.

### On to the appendices

That’s the end of the main text. The twelve appendices that follow are here to help you look up things you’ve met along the way. Dip into them in any order. For the meanings of `404` and `302` from Section 40-6, try Appendix E. For the command options we used in this chapter, turn to Appendix G. Appendix H covers settings for each mode, and Appendix L covers `AGENTS.md` and `hermet agents`. Each appendix gives the numbers of the sections where we used the examples. Look up what you need, then go back to that part of the book.

Next up — A guide to the appendices
