# Verification records and edge-case details

The [README](../README.md) covers only what a site author needs to decide how to write a site today. This document holds what was left out of the README:

- How things were verified (when, with what, and with what result)
- Detailed rules at the edges of checks and decisions
- When things took their current form

You can write a site without reading it. Read it when you want details on why a check stopped, or when you build the output without going through Hermet.

## SVG rules

As described under "Static files" in the README, Hermet adds one `_headers` rule for SVG (since 2026-11-23).

```
/*.svg
  Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox
  X-Content-Type-Options: nosniff
```

### What was verified

- In a local Chromium, we compared with and without this rule. With the rule, opening an SVG directly does not run scripts (`<script>`, `onload=`, and so on), and the SVG is isolated from the origin. `<style>` and `style` attributes inside the SVG still apply.
- We also verified it on real Cloudflare delivery with a test Worker (2026-11-23, Wrangler 4.162.0). SVGs at the root and in deep folders got these 2 headers, and non-SVG files (PNG) did not.

### How the check (`public.svg`) decides

The public directory check (`hermet-check-public`, `hermet deploy`, including `--no-build`) verifies that this restriction applies to each SVG, and stops if it does not.

- The check uses the headers that Wrangler and Cloudflare delivery actually add.
- Like Wrangler, `_headers` is read with leading and trailing whitespace stripped from each line, and rule URLs are normalized (everything from `?` and `#` on is dropped, `..` is collapsed, and spaces and the like are percent-encoded).
- Rules that Wrangler or delivery discards do not count as adding headers: two or more `*`, two or more `:name` with the same name, and `http://` or hosts with a port.
- If a later rule has the same normalized URL, only the later one is used.
- If the site's own rules remove either of the 2 headers (`! Content-Security-Policy`), the check stops. A removing line counts whether or not it is indented, and a rule with a host (`https://host/path`) counts too, as one that may match on any host.
- If another rule adds `X-Content-Type-Options` earlier with a different value, the browser sees only the first value, so the check stops. It passes only when every value is `nosniff` (because the order in which Cloudflare applies rules is not fixed; see "Order in which rules apply" below).
- The URL matched against the rules is the URL at which Static Assets returns the file (encodeURIComponent per segment; `#` in a file name becomes `%23`). Other spellings of the URL redirect to that URL.
- The cleanup that removes the rules of the previous static generation identifies rules with the same delimiters.
- Before static generation output is applied, both the SVGs being placed and the SVGs already in the public directory (those from `static/`) are checked against the merged `_headers`.

## Checks on finished HTML (the page CSP)

After the post-processing of static generation, and in the public directory check, the page CSP is also checked against the headers that are actually added at that URL.

- If any rule that may match removes the page CSP (`! Content-Security-Policy`), the check stops, even if another rule adds it back.
- Rules with a host are checked per host. A CSP removed for one host is not treated as restored by a rule for another host. The decision is made for each host's response separately (policies from another host's response are not mixed in).
- When several CSPs apply, each policy is checked with the directive that actually applies to the element: for `<script>`, the first of `script-src-elem`, `script-src`, `default-src`; for `<style>`, the first of `style-src-elem`, `style-src`, `default-src`.
- Policies that do not restrict the element, such as a policy with only `frame-ancestors`, are not counted. An inline `<script>` or `<style>` that no policy restricts makes the check stop.
- References (`<script src>`, `<link href>`, `<img src>`, `<source src>`) are resolved against the page URL. `../` works too. Differences in how HTML is written, such as letter case in tag and attribute names or whether quotes are used, are handled.

### Order in which rules apply

The order in which Cloudflare applies `_headers` rules is not necessarily the order in which they are written. Verified in production on 2026-11-23: when both `/x/a/` and `/x/*` add a CSP, a local `wrangler dev` applied them in written order, while production put the wildcard's value first.

So Hermet's checks make decisions that do not depend on the order (stop if any removing rule may match; pass the SVG `X-Content-Type-Options` only when every value is `nosniff`).

## Recovery when static generation fails

If generation or a check fails, `.hermet/public` (including the HTML and `_headers` of the previous static generation) and the previous manifest return to a state byte-for-byte identical to before the run (since 2026-11-23; before, the previous HTML and header rules were removed when the build started).

- **Copy**: generation first copies `.hermet/public` to `.hermet/previous`, and discards the copy on success. If a stopped run left it behind, the next generation restores that state first. If there is no copy, generation stops without touching `.hermet/public`.
  - Only regular files and folders are copied. A symbolic link in `.hermet/public`, `.hermet/public` itself as a link, or anything else that is not a file or a folder stops the run at this copy, before the build, and the message names it (since 2026-12-01; before, a link was followed: the copy held the contents of the file it pointed to, and restoring put that file in the link's place). Nothing is changed and no part of the copy is left. The run does not go on to a build that might have rewritten the folder: remove what is named and run again.
- **Stamp**: after restoring, the time of `.hermet/rebuild-stamp` is set to now. The build script of the Worker build watches it, so on the next build cargo always reruns the build script and rewrites the public files (images in `static/`, Client Island JS, `_headers`) from the current sources. This keeps a retry after a failed run that changed images in `static/` from passing with the restored old images.
- **Lock**: static generation and regular Worker builds for the same site run one at a time (an OS file lock on `.hermet/prerender.lock`). If runs overlap, the later one waits. It waits up to 30 minutes; on timeout it stops without touching `.hermet/public` or the manifest.
- **Handing the lock to child processes**: On Unix, the Worker build, native renderer and assembly command inherit the lock. When the build finishes or reports an error, Hermet explicitly unlocks it so that a long-lived compiler cache server cannot keep the next build waiting. If Hermet is killed before it can unlock, the next build waits for surviving processes that still hold the descriptor.
  - Unix tests confirmed that `cargo`, `rustc`, build scripts, `worker-build` and `sh` kept the inherited descriptor open.
  - An interruption such as Ctrl+C can also leave a compiler cache server holding the descriptor if the server started during the build.
  - There is no such guarantee on Windows, or with build commands that close FDs themselves.
- **Not restored**: the Worker build output (the folder of `main`, `build/`) is not restored. If a run stops in rendering, assembly or checks after the build succeeded, the Worker is the new build and `.hermet/public` is the previous one.

## Custom domains, against the real API

`Worker::domains` was run against Cloudflare's API on 2026-12-02, with throwaway Workers and throwaway host names of a real zone, all removed afterwards. After each deploy the account's custom domains and the Worker's `workers.dev` setting were read back. There were two runs.

**The command built from `a261b83`**

| Case | What was seen |
|---|---|
| First deploy with one domain | Attached. `workers.dev` and the preview URLs off |
| A second domain added to the list | Both attached |
| The first taken out of the list | Removed; the result names it |
| A deploy without `Worker::domains` | The attached domain stays |
| Another Worker lists the first Worker's domain and a new name | Stops and names the Worker that has it. Neither name changes |
| The list sent without an override for another Worker's domain (the API called directly) | Cloudflare refuses it: 409, code 100116 |
| The Worker's own domain with preview traffic turned on, then a deploy | The list was sent, and Cloudflare refused it the same way (409, 100116, "already in use by other custom domain"). The domain was unchanged. The message of that build said to remove the domain from the Worker |

**The command built from `4c301e1`** (it stops before the list is sent for the Worker's own changed domain, and says to set it back)

| Case | What was seen |
|---|---|
| The Worker's own domain with preview traffic turned on, then a deploy | The plan marks the domain `modified: true`. The deploy stops before the list is sent and says to set the domain back to production traffic only. The domain and `workers.dev` are unchanged |
| The same with production traffic off and preview traffic on | The same |
| The domain set back to production traffic only, then a deploy | The plan marks it `modified: false`, and the deploy passes |

In both runs the domain's settings were changed through the API, not in the dashboard: what was seen is how a deploy meets a domain in that state, however it got there.

Not run: a host name that has a DNS record of its own (the token of the check could not make a DNS record).

**The API called directly, on 2027-01-01** (throwaway Workers, all removed afterwards). Since [#87](https://github.com/toshi-kuji/hermet/issues/87), `hermet deploy` no longer sends the list: it attaches and removes domains one by one.

| Case | What was seen |
|---|---|
| The list sent without a domain that serves Previews alone | The domain is removed |
| The list sent with it, with the same settings | It stays |
| One domain that another Worker has, attached with `PUT /workers/domains` | Cloudflare refuses it: 409, code 100116 |
| A domain for Previews alone, on a Worker without a production deployment | Cloudflare refuses it: code 100124 |

**The command that changes domains one by one, on 2027-01-01** (built from `db7e8038`, with two throwaway host names, all removed afterwards). After each deploy the account's custom domains were read back.

| Case | What was seen |
|---|---|
| First deploy with `.domains([A]).preview_domain(B)` | Both attached: A for production alone, B for Previews alone |
| `.domains([A])` alone | B stays, and the result names it |
| `.preview_domain(B)` alone | A stays |
| B set to serve both through the API, then `.domains([A])` | Stops before anything is written |
| The same, then `.preview_domain_detached(B)` | Stops before anything is written |
| The same, then `.domains([A, B])` | Passes, and B still serves both |
| B serves Previews alone, then `.domains([A]).preview_domain_detached(B)` | B is removed, and A stays. The next deploy with the detached line says that there is nothing to remove |
| `.domains([B])` in place of `.domains([A])` | B is attached and A is removed |
| A name that has an A record of its own, added to the list | Not in the plan's `conflicting`. Cloudflare refuses the attachment: 409, code 100117. The deploy stops at the custom domain step. The record and the other domain are unchanged |

**The same, built from `5a83440e`**, with the same two host names, on the same day. Since that build, a deploy removes only what was to be removed before the upload.

| Case | What was seen |
|---|---|
| `.domains([A])`, and B attached for production through the API during the upload | B stays, and the result names it. The next deploy removes it |
| A Worker that does not exist yet, with `.preview_domain_detached(B)`, where B is another Worker's | Stops before anything is written. No Worker is made |
| Several deploys within a minute | One was answered with 429 (code 971, too many requests) when it asked for the plan, and stopped before anything was written |

The domains were changed through the API, not in the dashboard.

## `hermet d1 migrate --preview`: what production has now

Run on 2027-01-01 with a throwaway Worker and two throwaway D1 databases (one for production, one for Previews), all removed afterwards. `cloudflare.rs` named the right database for each throughout: only what was deployed changed.

| Case | What was seen |
|---|---|
| The Worker does not exist (`--plan`) | Cloudflare answers with code 10007. The command goes on |
| The Worker is deployed with production's database (`--plan`) | Goes on |
| A version that binds the database for Previews, as `OLD_DB`, is uploaded and not deployed (`--check`) | Goes on: it is not in the current deployment |
| The same version gets 10% of the traffic | Stops, and names `OLD_DB`. The database was read afterwards: no table was made |
| The first version has all of the traffic again | The migration is applied, and `--check` then returns 0 |

Not tried: a token with `Workers Scripts: Read` alone.

## The `_headers` rule limit and merging

### Why 100

`_headers` can have up to 100 rules. This is the Cloudflare Static Assets limit, and Wrangler 4.172.1 has the same value (the default of `maxRules` in its `parseHeaders`). Beyond it, it warns and ignores the remaining rules. A local `wrangler dev` was confirmed to use rules up to the 101st and to ignore them from the 102nd.

Static generation writes one rule per page, so a site hits this limit at around 100 pages. So, only when there are more than 100 rules, the rules of pages in the same parent folder that add the same headers are merged into one rule `/parent-folder/:p/` (since 2026-11-23). `:p` matches exactly one segment that contains no `/`. With 100 rules or fewer, nothing is merged (the served responses do not change at all).

If the combined count still exceeds 100, Hermet tries a second pass. A rule such as `/docs/v1/:folder/:page/` can replace the individual rules and first-pass rules at that depth. The prefix can be arbitrarily deep. Only the last two segments vary. Each additional variable would broaden the set of matches and require separate verification. A broad `*` would also match redirects and other assets.

The second pass starts from the same eligible pages. Each pass tries all independent replacements together and compares the responses for every URL and host scope against the original, including header values and order. If any response differs, Hermet splits the batch in two and retries each half with all earlier successes in place. A replacement that fails on its own is skipped.

A different policy anywhere in a group prevents that replacement. Earlier merges and independent groups are preserved. Only if both passes leave too many rules does Hermet try sharing the Service Worker version and repeat the passes as needed. A site that used to need a shared version can now retain individual versions, changing both `_headers` and `/sw.js`.

### Conditions for merging

- Merged rules are those for pages ending in `/` (`<URL>index.html`) that match exactly the page URL and add only the 4 headers Hermet adds to pages (`Content-Security-Policy`, `X-Content-Type-Options`, `Referrer-Policy`, `Cache-Control`).
- Each pass skips a proposed rule if a header value contains any placeholder used by that rule. Static Assets substitutes the matched segment even inside a longer word. For example, `:prod` contains `:p`, so it prevents a merge into `/parent/:p/`. It can still be used with `/prefix/:folder/:page/`.
- Rules with other headers (such as a `Permissions-Policy` added by middleware) or removing lines (`!`), and pages that other rules match, are not merged. The order in which Cloudflare applies rules is not fixed, so overlaps can change the order of values.
- The response headers of every URL that Static Assets answers are compared before and after merging, including values and order; if even one differs, that group keeps its individual rules. The compared URLs are every file, redirects to pages (`/x/a`, `/x/a/index.html`, `/x/a//`, `/x//a/`, and so on), and the sources of `_redirects`. URLs without a static file are answered by the Worker and get no `_headers` (verified in production).
- If `_redirects` has a source with a wildcard (`*`), a `:name`, or a host, nothing is merged (because it cannot be known which URLs are redirected).
- Fixed-URL redirect sources are normalized the same way as Wrangler and added to the compared URLs: a `/` is added, everything from `?` and `#` on is dropped, and `.` and `..` are collapsed (`/g/x/../old/` becomes `/g/old/`). Encodings such as `%2F` are not decoded (delivery matches `/g/old%2F/` against rules as a single-segment URL). A group whose merge would also add headers to that redirect is not merged.
- On sites whose `[assets] not_found_handling` is anything other than `none` (Static Assets also answers URLs without a static file), nothing is merged.
- If there are still more than 100 rules, generation stops and reports the number of rules and the limit (nothing is applied). For each folder with two or more page rules that were left as they were, it also says what stood in the way (`fold_page_rules_for_build`): the pages whose headers differ from the folder's largest group and the header names, a page with a header outside the set above or a removal line, a page with more than one rule or without a rule, a page from `name.html` (its URL has no trailing `/`, and the merged rule would match the redirect to it), the rule that also matches a page, a source in `_redirects` in the folder, or that folding would change a response. Headers are compared as written, so a page with the same headers in another order is reported as differing in the order of the header lines. Where merging is off because of `assets.not_found_handling`, one sentence names that setting. A pattern or a host in a `_redirects` source stops all merging, and is reported alone with the source as written.

### The one thing that changes when rules are merged

A URL that points to a page with a different `%` spelling (`/x/%61/`) gets a 307 from Static Assets to the correct URL (`/x/a/`). That 307 also gets the 4 page headers (it is a redirect response with no body).

### Time to fold independent groups of pages

Each group below has two sibling folders with one page each. All pages have the same four headers. The table gives the median of five calls to `fold_page_rules_for_build` on the same machine with Rust 1.100.1 and the workspace release profile. It excludes fixture setup and the rest of the build.

| Pages | Groups | One comparison per group (`d40a9cd`) | Batched comparisons |
| ---: | ---: | ---: | ---: |
| 200 | 100 | 170.38 ms | 6.19 ms |
| 400 | 200 | 1.04 s | 18.86 ms |
| 800 | 400 | 6.58 s | 65.43 ms |

Each group produces one rule. The last two cases still exceed the 100-rule limit. The benchmark measures the work before the builder decides whether to retry or report the excess.

Run `cargo test --release -p hermet-syntax --test fold_scaling -- --ignored --nocapture`. To compare with `d40a9cd`, copy the same `crates/hermet-syntax/tests/fold_scaling.rs` into that checkout. The test also times folders with two pages each to exercise the first pass.

### Local verification of two named segments

With Wrangler 4.172.1 and a local Worker fallback, a bilingual book fixture with 718 HTML pages went from 118 combined rules after the first pass to 38 after the second. All 694 book URLs returned 200 with the expected page headers.

- For each book URL, five spellings redirected to the canonical URL with a 307 and no page headers (3,470 responses). These were the path without its final slash, the path with a double slash at the end or between the last two segments, and the paths ending in `index.html` or `index`.
- A separate check covered `/book/chapter-01/01-01/` and `/ja/book/chapter-01/01-01/`. Encoding the first character of the chapter, the section or both (for example, `/book/%63hapter-01/%301-01/`) gave six 307s to the canonical URLs. Each carried the same four page headers as the corresponding 200. The five spellings above still redirected without those headers.

### Production verification of two named segments

For v0.13.0 Phase 3 ([#424](https://github.com/toshi-kuji/hermet/issues/424)), we checked hermet.build after [deploying `906552a` to Cloudflare](https://github.com/toshi-kuji/hermet/actions/runs/50560028620). The [website build](https://github.com/toshi-kuji/hermet/actions/runs/50559922076) produced 40 header rules. Two rules, `/book/:folder/:page/` and `/ja/book/:folder/:page/`, covered 692 sections and appendices. Each cover had its own rule.

All 4,170 distinct GET requests passed. We checked the first response without following redirects and compared the values of `Content-Security-Policy`, `Cache-Control`, `Referrer-Policy` and `X-Content-Type-Options` with the locally generated `_headers` for the same source tree.

| Request | English | Japanese | Response |
| --- | ---: | ---: | --- |
| Canonical URL, including the cover | 347 | 347 | 200 with all four headers |
| Five alternate spellings per page, as above | 1,735 | 1,735 | 307 to the canonical URL with none of the four headers |
| First character of the chapter, section or both percent-encoded on section 1-1 | 3 | 3 | 307 to the canonical URL with the same four headers as the 200 |

### Verified in production

How `/parent-folder/:p/` matches was also verified on production Cloudflare (2026-11-23, 11 URLs on a test Worker).

- It was added to the page's 200.
- It was not added to the 307s of `/x/a`, `/x/a//` and `/x//a/`.
- It was added to the 307 of `/x/%61/`.
- It was not added to a `_redirects` 302 in another location, and was added to a `_redirects` 302 in the same folder.
- For a redirect source containing `..` (`/g/x/../old/`), a local `wrangler dev` collapsed it and redirected `/g/old/`, while production did not redirect. Hermet compares the collapsed form (erring on the side of not merging), so the served responses do not change either way.

## `Cache-Control` of a generated page

A statically generated page is served with `Cache-Control: public, max-age=0, must-revalidate` (the value Static Assets gives a file without a rule). Until 2026-12-03 it had the `private, no-store` of a page the Gate answers.

### What was verified

On 2026-12-03, Chrome 158, Firefox 160 and 161, and Safari 27.2 were driven through WebDriver on macOS 15 and macOS 26 (GitHub Actions, run 47092136411; the script is not kept in the repository). Two pages that link to each other were served over HTTPS by a server written by hand that answers as Static Assets does (a strong `ETag`, 304 for `If-None-Match`), once for each value below, each twice. Both systems gave the same results.

| | `private, no-store` (before) | `no-cache` | `public, max-age=0, must-revalidate` |
|---|---|---|---|
| A link to a page seen before | downloaded again (all three) | asked, 304 (all three) | asked, 304 (all three) |
| Back and Forward, Chrome | from the back-forward cache; in one run of two, the first Back and the first Forward were downloads | from the back-forward cache | from the back-forward cache |
| Back and Forward, Firefox | downloaded again; what was typed in a field is lost | no request; what was typed is kept | no request; what was typed is kept |
| Back and Forward, Safari | downloaded again | from the back-forward cache | from the back-forward cache |
| After a deploy, a link to the page or its address | the new page | the new page (asked, 200) | the new page (asked, 200) |
| After a deploy, Back | Chrome: the page of before (back-forward cache). Firefox, Safari: the new page | the page of before (all three) | the page of before (all three) |

- The two candidates did not differ in any browser. The one chosen is Static Assets' own default, and it says the response is not per-user.
- In Firefox, Back to the first page of the session showed the browser's copy without a request, and was not a restore from the back-forward cache (`pageshow` with `persisted` false); Forward was one. A page without any `Cache-Control` did the same, so this is not an effect of the value.
- The same Back and Forward on [hermet.build](https://hermet.build) as it was served that day (`private, no-store`): Chrome restored both pages from the back-forward cache; Firefox and Safari downloaded both again in full.
- Static Assets answers a conditional request for a generated page with 304: `GET https://hermet.build/` with `If-None-Match` set to the page's `ETag` (also in its weak form) gave 304, and another value gave 200 (2026-12-03).

Not checked: Safari on an iPhone, and the new value on real Cloudflare delivery (it is the value Static Assets already gives the other files of a site).

## The loader of `load` in Safari

On 2026-12-03, Safari 27.2 was driven through safaridriver on macOS 15.8.2 and macOS 26.7.2 (GitHub Actions, run 47183403458; the script and its workflow are not kept in the repository). It opened the pages that `hermet build` generates for `examples/client-loading`, served by `hermet dev`, so what ran is the loader as a site gets it (an inline script that is not a module, allowed by its hash, calling `import()` for a file named in the import map's `integrity`). 17 checks on each system, all passed:

- **With the page**: none of the three files is fetched, and none of the three elements is defined.
- **`load="hover"`**: the file is loaded when the pointer comes over the element, and a click after that is handled by the JS. On the page read again, it is loaded when the keyboard focus enters the element (`focus()` on its button).
- **`load="visible"`**: not loaded at the top of the page, nor at 400 px from the screen; loaded at 100 px from the screen, before the element is on screen.
- **`load="media (max-width: 600px)"`**: not loaded on a window 1200 px wide; loaded when the window becomes 480 px wide; loaded with the page's first reading on a narrow window; a page without the element loads nothing.
- **Other pages**: the chart is drawn with the library its Client Island imports (`/chart`); an element that a Server Island returns is found by `visible`, and the chart from another Server Island is drawn (`/late`).
- The policy refused no script on any of these pages (`securitypolicyviolation`, listened for after each page had loaded).

One earlier run of the same day (47181937428) reported, on macOS 26 only, that the policy refused Safari's own request for `/favicon.ico` (`img-src`). The test site has no image and no `public/favicon.ico`, so its policy has no `img-src`; it is not about the loader.

Not checked: Safari on an iPhone, a touch in Safari, and this loader in Firefox.

## Serving Client Island JS from Static Assets

- On 2026-11-21, on the sample shop, we counted 10 openings of a product page in a new browser. The 10 JS fetches were recorded under Static Assets, and Worker executions were only the 10 for the pages (before, the Gate also ran for the JS).
- As far as we saw on this account that day, the free plan's daily limit counter matched the number of Worker executions and did not include Static Assets delivery. How it is counted for paid-plan billing was not checked.
- Whether the previous version's JS can still be fetched after the next deploy has not been checked yet (to be checked at the next deploy that changes the JS content).

## `hermet deploy`

### What was verified

- Deploying `[assets]` (static files; since 2026-11-22) was verified on a real Cloudflare account from a CI job that deploys the same site with `hermet deploy` and with the pinned Wrangler and compares the two (run 45021680602 of the working repository). The static file upload (sent in buckets), the served bodies and Content-Type, and the empty listing were the same as with the pinned Wrangler 4.162.0 (record: `compare/parity-assets-2026-11-22.json`).
- The one-at-a-time upload mode was not chosen by the real API, so it has been verified only against a local mock API.
- `hermet deploy --no-build` (since 2026-11-22) is in real use for the 3 samples (shop, law, guide), split into a build job and a deploy job in GitHub Actions (`docs/ci-examples/deploy-*.yml`). Sites built with a command other than `worker-build` have not been verified yet.
- `[observability]` is sent in the same shape as Wrangler 4.162.0 (since 2026-11-22). Verified against the real API from the parity CI (2026-11-23, run 45234998931): with `enabled = true`, `head_sampling_rate = 0.25`, and `logs` (`enabled = true`, `invocation_logs = false`), the settings read back from both Workers had exactly those values and were identical, for the pinned Wrangler 4.162.0 and for the latest version. Afterwards CI turns logs off on both test Workers; the API then reads back no observability setting, the same as before.

### Details of choosing the account

The accounts visible to a token are those in `/accounts` that are also in `/memberships`. Only when the code of the first error from `/memberships` is 9106 or 10000 (a token that cannot read it) is the account chosen from `/accounts` alone; any other failure stops. If a list cannot be read through to the last page, it also stops without choosing (since 2026-11-22; before, only environment variables were read).

### Telling worker-build builds apart

worker-build 0.9.0 from crates.io does not write the Shared Renderer entrypoint (named `Shell` until 2026-11-25, and `Renderer` until 2026-12-22), even though the version number is the same. It is told apart by linking the `worker-build` that actually runs (the first one found on PATH) to cargo's install records (`cargo install --list --root <that root>`) and looking at where it was installed from (since 2026-11-22). When they cannot be linked (for example, it was placed by something other than `cargo install`), only a warning is printed.

## The site's Service Worker

On 2026-12-05, `tests/offline.mjs` of `examples/offline` ran in Chromium (Chrome for Testing 158.0.8127.36, headless) against `hermet dev`, which the test starts. The browser reaches it through a proxy of the test that can close every connection (the network cannot be reached) and can answer one URL with other contents or other headers (an answer from another deploy). The test makes eight deploys by editing the site's files; `hermet dev` builds and serves each. 39 checks, all passed:

- **Registration**: a page rendered on request has `trusted-types hermet-sw; worker-src 'self'` and registers the Service Worker for `/`; the browser reports no CSP or Trusted Types violation. The one cache (`hermet-sw / <version>`) holds the three generated pages, the font CSS file and its font, the image of `static/`, both images of `public/` (one is only in a `srcset`) and the Client Island's JS, and the entry that marks the cache as complete; not the rendered page.
- **Offline**: a page that was never opened shows its text, styles, the font and the images, and its Client Island (`load="hover"`) works; it also opens with a query string. The rendered page does not open.
- **Online**: a stored page is answered by the network, and that answer is not stored.
- **A version that is not whole**: a file with other contents than the build recorded, or a page with another version in `hermet-sw-version`, and the new version is not installed; its cache is deleted and the version before keeps working offline (the files still being stored are given up first).
- **A deploy that changes only an image at a fixed URL**: the new image is shown at once online; the new version is installed, waits while pages are open, and takes over once they are closed, deleting the cache of the version before.
- **A deploy that goes back** (version 1 in use, version 2 waiting, the site deployed as version 1 again, one page answered as of another version): the cache of version 1 has the same entries as before and version 1 still answers offline, whole. Version 2, deployed again, waits and then takes over.
- **A deploy that changes only the pages' policy** (`Config::web_analytics()`): a new version, with the same pages and files.
- **A tab left open across a deploy**: the Client Island's file from before answers 404 on the server, and the open tab still loads it; a page opened meanwhile is the new one and gets the new file from the network; a page opened offline meanwhile is of the installed version, whole.
- **Another scope** (`/` to `/docs/`): the registration for `/` removes itself and its cache once its pages are closed; a generated page outside the new scope does not open offline.
- **`ServiceWorker::removed()`**: no registration and no `hermet-sw ` cache is left; a cache with another name is left alone; the pages have `trusted-types 'none'` again.

**Firefox and WebKit** (2026-12-05; `.github/workflows/offline-browsers.yml` runs the same test with the browsers Playwright 1.63.0 ships). Firefox 155.0 on Linux and WebKit 26.6 on Linux: 39 checks, all passed. WebKit 26.6 on macOS (the engine of Safari, not Safari itself) with a profile folder, as a browser a person uses has: 39 checks, all passed, three runs out of three. Without a profile folder (Playwright's default, a context that keeps nothing on disk) it failed three of them, seven runs out of ten: after the installation of a version failed, every cache of the site was there with no entry left, also a cache the Service Worker never touches, so the version in use no longer answered offline. The same ephemeral-context loss without a profile folder was later seen on WebKit 26.6 on Linux as well (every cache on the origin left with no entries after a failed installation or once its pages were closed). The loss is the browser's, in that kind of context; why is not known, and Safari's Private Browsing was not checked. The workflow runs both WebKit jobs (macOS and Linux) with a profile folder (`PROFILE=1`). While this was looked for, the Service Worker was changed: it stored six files at a time and, when one failed, deleted the cache at once while the other five went on fetching and writing into it; now it stops the others and deletes the cache after all of them have ended. That was not the cause (the runs without a profile folder failed after it too) and is kept.

**On Cloudflare** (2026-12-05; the site deployed as a Worker with a workers.dev address, checked in Chromium through a proxy that can cut the network). 13 checks, all passed: `/sw.js` arrives as JavaScript with `Cache-Control: no-cache`, `nosniff` and its own policy; the three generated pages arrive with `hermet-sw-version` and the policy that lets them register, the page rendered on request with that policy and without the header; the Service Worker is installed with its ten entries and the browser reports no violation; offline, a page that was never opened shows its text, styles, the font and the images, its Client Island works, a query string does not matter, and the page rendered on request does not open.

**Safari itself**, by hand (2026-12-05; the same deploy; a Mac and an iPhone on the releases of macOS and iOS current on that day, version numbers not recorded): after one visit, with the network turned off (Wi-Fi off on the Mac), a page that was never opened shows its text, the font and the images, and on the Mac its Client Island loads and works. One thing differs on the Mac: the first page opened after Wi-Fi is turned off takes about 5 seconds, once; the next ones open at once. Chrome on the same Mac and Safari on the iPhone open the first one at once too. The Service Worker asks the network for a page before it uses the stored copy, so it waits until Safari reports that the request failed. It is left as it is.

Not checked: in Safari itself, anything but the first installation and opening pages offline (a failed installation, a new version, another scope and the removal are checked in Playwright's WebKit only); Safari's Private Browsing; a proxied domain with Web Analytics on (the version header, and the installation); whether any Cloudflare feature changes a file other than HTML on its way out, which would keep a version from being installed; a render package of its own in a browser (the build's part is covered by `service_worker::tests` in hermet-build).

## Worker Previews (`hermet preview`)

**On Cloudflare** (2027-01-01; throwaway Workers on `workers.dev`, and one domain for Previews; Chromium). The sites were the blog template of `hermet new`, and the knowledge-base sample with an R2 bucket, a queue, a Durable Object and another Rate Limiting namespace added.

- **A static site**: on a new branch of a site that was deployed, `hermet preview` without options or settings made the Preview, named after the branch. It asked Cloudflare nothing about storage.
- **Production**: its deployments, versions, bindings, settings, secrets' names, schedules, domains and `workers.dev` settings, and the status, headers and contents of its pages, were the same before and after a Preview was made, used, updated and deleted.
- **Storage**: what was written through a Preview to D1, KV, R2, a queue and a Durable Object was not in production's, and the other way round. Two Previews had Durable Object storage of their own. With the limit of a Preview used up (5 of 80 calls passed), production's calls passed. An article changed in the Previews' database was shown by the Preview and not by production, so the cache of pages is not shared either.
- **Sessions**: a login went on after an update. The cookie of a Preview was not accepted by production or by another Preview that used the same KV namespace, and production's was accepted by no Preview. With a session key in the Previews Base, a Preview of a site without sessions was made without that key; the update that added a login made one of its own, and a login went on after the next update.
- **Pages**: CSS in the page and as a file, an image, a Client Island that calls an API, and the login form, at the root of the host and under `/blog`. No error in the console.
- **`noindex` and canonical URLs**: on `workers.dev` and on the domain for Previews, `X-Robots-Tag: noindex` was on rendered pages, an API's answer, a 404, CSS, JavaScript and an image (on generated pages, looked at on `workers.dev` only), and the canonical URLs and the sitemap named production's address. The domain answered some minutes after the deploy that added it, once its certificate was there.
- **Before the first deploy** of a Worker with a Durable Object: the Preview was made, and the deploy after it made production.
- **Secrets** (`hermet secret put <KEY> --preview`, on a site with sessions): before the first deploy, the command made the Worker, and the Preview made after it read the secret. With `--name`, a new secret and a changed one were read by that Preview within seconds, its other secret stayed, and a login went on, also after the next `hermet preview`. A change of the shared secret did not reach the Preview that existed. Production's secrets, versions and deployments were the same before and after.

What Cloudflare's answers showed about an update: a secret that is not sent is gone, unless the Preview was made while the Worker had a Previews Base. `{"type":"inherit"}` keeps it, and refuses a name that only production has. `null`, which takes a binding off, is refused for a Preview made without a Previews Base (code 10021, `'env.NAME' must be an object`).

What they showed about secrets: a request with one secret, to the Previews Base or to a Preview's latest deployment, leaves the others as they are. The Previews Base also takes a value over 5 KB, and then every Preview made with it is refused (code 10054), so the command checks the size itself. A Preview takes over the Previews Base as it is when the Preview is made, not when it is first deployed.

Not checked: Firefox and Safari; the email a Preview sends; Workers AI and Images in a Preview; `cloudflare_access` with an application that covers a Preview's host.

### CPU and heap profiles of a Preview

Run on 2027-01-01 through Cloudflare's API (`POST …/previews/<id>/deployments/<id or latest>/profile`), on a throwaway Worker on `workers.dev`, with the release build `hermet preview` makes and no change to how the site is built unless the table says so. Requests to one API route were sent before and during each capture, each with a query of its own. The profiles were read with `go tool pprof`. The CPU time is what the samples add up to in one capture.

| Site | Captures | CPU time in one capture | What the profile named |
|---|---|---|---|
| Two short loops of arithmetic, three times as much work in one as in the other | 16, of 3 seconds | 60–171 ms | `_worker_fetch`, the Worker's entry, with 77–92%. Neither the route nor the two functions |
| A search: 1,500 products are written as text, parsed, their words counted, and ranked | 8, of 4 seconds | 49–134 ms | The route (`ApiRoute<…::manifest::cpu, …>::get_at`), with 82–93% including what it calls, and functions of the standard library (`Matches::count`, `RandomState::hash_one`, the sort). None of the site's four functions |
| The same search, with the names kept (below) | 5, of 4 seconds | 89–253 ms | The site's four functions, in the same order each time: 45–47%, 19–23%, 13–15% and 7–10%, including what they call |

- **Why the names were missing.** The functions had been inlined into their callers. Both the compiler and `wasm-opt`, which `worker-build` runs after it, can do this. With `#[inline(never)]` on the four functions alone, the compiler kept them and `wasm-opt` still inlined them.
- **Keeping them, to look into one function.** On a branch for measuring, `#[inline(never)]` on the functions, and this in the site's `Cargo.toml`. It is not for production: the code is then not the code production runs, and it can be faster or slower. The Wasm grew from 303,668 to 312,645 bytes after gzip.

  ```toml
  [package.metadata.wasm-pack.profile.release]
  wasm-opt = ["-O", "--all-features", "-g", "--one-caller-inline-max-function-size=0"]
  ```

- **`latest` and a deployment's ID** gave the same: 8 captures each of the first site, in turns, under the same requests. All had samples.
- **After a deployment**, both answered 404 (code 10393, "No recent executions were found for this Worker") for a while, although requests were being answered. In the one run that was timed, the first capture succeeded about 80 seconds after the deployment.
- **Heap**: 6 captures of 3 seconds, of an API that allocates 4 MB for each request. Four were empty, and two had one function of the JavaScript around the Wasm (`__wbg_cf_…`). What Rust allocated was in none.

For these reasons Hermet has no command of its own for profiles: it could not bring back a name that the build took out, and Cloudflare's dashboard and CLI show the rest.

Not checked: the dashboard's view and the `cf` command (the API was used); a page's route, a form and a Durable Object.

## When things took their current form

The list of "since when" items left out of the README.

| Date | Change |
|---|---|
| 2026-11-21 | Client Island JS is served from Static Assets instead of the Gate |
| 2026-11-22 | CSP declarations `manifest` and `images` (`manifest-src 'self'`, `img-src 'self'`) |
| 2026-11-22 | Static generation with native rendering (experimental). `examples/guide` converts the body with fhl, without Node.js |
| 2026-11-22 | `hermet_build::run()` writes to `.hermet/public` only for the Worker (wasm32) build (before, every build of the generation binary or of a native `cargo test` removed the pages just generated) |
| 2026-11-22 | `hermet deploy` supports `[assets]`, `--no-build`, `[observability]`, and choosing the account from `account_id` and the token. `secret put` ignores `[build] command` |
| 2026-11-22 | Detects and stops on the incompatible worker-build (0.9.0 from crates.io) |
| 2026-11-23 | The `_headers` rule for SVG, and its check |
| 2026-11-23 | Restores `.hermet/public` when static generation fails. Generation for the same site runs one at a time |
| 2026-11-23 | Merges page rules when `_headers` has more than 100 rules |
| 2026-11-23 | `[observability]` verified against the real API in the parity CI |
| 2026-12-01 | The copy taken before static generation refuses a symbolic link at or in `.hermet/public` (before, it was followed) |
| 2026-12-02 | `Worker::domains` run against the real API (above) |
| 2026-12-03 | A generated page is served with `Cache-Control: public, max-age=0, must-revalidate` (before, `private, no-store`) |
