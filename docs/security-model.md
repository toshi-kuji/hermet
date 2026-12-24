<!-- Made from security/model.json by scripts/security-model.cjs. Change the definition and run: node scripts/security-model.cjs -->

# Hermet's security model

What Hermet protects, how we test it, and what remains your responsibility.

This page is for a developer who is deciding whether to use Hermet, or who wants to know what is left to do on a site made with it. It is a list of the protections Hermet has today, each with the tests behind it and with what those tests do not show.

Hermet has not undergone an independent security audit. The tests named here are the project's own.

To report a vulnerability, see [SECURITY.md](../SECURITY.md).

| Property | How it is verified |
|---|---|
| [One visitor's data stays out of HTML that is shared](#shared-html) | Repeatable check, which is also run on Workers broken on purpose |
| [The code of a shared page cannot ask who the visitor is](#shared-load) | Tests in CI |
| [Who may open a page, a form or an API is decided first](#who-may-open) | Tests in CI |
| [Another website cannot send a visitor's form or call the site's private APIs](#other-sites) | Tests in CI |
| [Text from data stays text](#escaping) | Tests in CI |
| [Only the scripts of the build run in a page](#page-scripts) | Tests in CI |
| [Known vulnerabilities in dependencies](#dependencies) | **Not verified** |

## What is protected

- What a site shows to one visitor alone, such as a name, a cart or an order.
- Pages, files and answers for logged-in users, for some member types, or for the people Cloudflare Access lets in.
- What a form or an API changes for the visitor who sends it.
- The pages themselves: which scripts run in them.

## Who can supply input

- Anyone on the internet chooses the URL, the headers, the cookies and the body of a request.
- Another website that is open in the visitor's browser can send requests to this one.
- People who can write into the site's data choose text that pages show later, such as a product name or a comment.

The site's own code, the people who can deploy it, and Cloudflare are trusted. Hermet does not protect a site from them.

## Where trust changes

| From | To | What passes |
|---|---|---|
| Browser | Gate | Every request the Worker handles arrives here, in front of the cache. The Gate decides who may have a page, a form or an API before the site's handler runs. |
| Gate | Shared Renderer | To have something rendered, the Gate makes a new request with the path alone: no query, headers or cookies. Only for a file that is the same for everyone (a `File` at `shared(…)`) does the `Range` of the request go with it. |
| Shared Renderer | Shared cache | What the Shared Renderer returns is kept under its path and the Worker's version and, for a page rendered once per member type, that type. It is given to everyone who may open the page. A public page with `.keep_across_deploys(version)` has another key in place of the Worker's version: the site's files, policy and templates, the version the site gave the page, how long it is kept, and the names of its Server Islands. Server Islands are rendered in the Gate at each request, and what they show is never in the cache. |
| Site's data | Page | The Shared Renderer reads only the databases and stores that the site names as shared data. Text from them is escaped where it goes into HTML. |

## Properties

<a id="shared-html"></a>
### One visitor's data stays out of HTML that is shared

`shared-html` · Repeatable check, which is also run on Workers broken on purpose

The HTML that is cached for everyone holds nothing of the visitor who caused it to be rendered. A visitor's own part of a page comes in Server Islands, and each visitor gets their own, also when many ask at once.

**How.** The code that renders shared HTML runs in the Shared Renderer, which never receives the visitor's request. The Gate renders Server Islands at each request and adds them after the shared HTML.

**It holds when:**

- The data the page reads is the same for everyone who may open the page.

**Your responsibility:**

- Do not read one person's rows in a page's `load`. Hermet gives `load` no way to know who asks, but it can read every table of a database that is named as shared data, and what it reads goes to everyone who may open the page.
- Do not keep a visitor's data in a global variable. The Gate and the Shared Renderer can share one process.

**In the code:** [`crates/hermet/src/runtime.rs`](../crates/hermet/src/runtime.rs), [`crates/hermet/src/cache.rs`](../crates/hermet/src/cache.rs)

**Tests:**

- [`examples/access-checks/tests/shared-page.mjs`](../examples/access-checks/tests/shared-page.mjs): Three people open one cached page: the first render, the kept copy, 30 requests at once with a copy and without one, and what the cache holds.

To run the check, in `examples/access-checks`:

```sh
hermet build
node tests/shared.mjs
```

The same command runs it on Workers that are broken on purpose, and fails if the check does not notice:

- The Shared Renderer writes the person who asks into the shared HTML
- The cache is in front of the Gate
- People who ask at the same time are mixed up

**Not verified:**

- The check runs the built Worker in workerd on one machine, with the stand-in for Cloudflare's cache that `hermet dev` uses. No automated check runs on Cloudflare.
- The three people are told apart by Cloudflare Access. Pages for the site's own members (`only_for`) are not part of this check.

<a id="shared-load"></a>
### The code of a shared page cannot ask who the visitor is

`shared-load` · Tests in CI

A `load` that reads the session, a cookie, the query or the person from Cloudflare Access through its context does not compile.

**How.** Each kind of page gives its `load` a context type that has only what is safe for that page. The methods for the visitor are on the contexts of Server Islands, forms and APIs.

**It holds when:**

- The site's code goes through the context it is given.

**Your responsibility:**

- What the shared data holds. The types cannot tell a product from a customer's address.

**Known limits:**

- The types cover what the context gives. Code that goes around it, for example through a global variable, is not checked.

**In the code:** [`crates/hermet/src/context.rs`](../crates/hermet/src/context.rs)

**Tests:**

- [`scripts/check-get-deps.cjs`](../scripts/check-get-deps.cjs): Compiles small sites for Wasm, and requires the compiler to name the method that is missing.
- [`crates/hermet/tests/context_types.rs`](../crates/hermet/tests/context_types.rs): The handlers a site may write keep compiling.

<a id="who-may-open"></a>
### Who may open a page, a form or an API is decided first

`who-may-open` · Tests in CI

Where the site writes `only_for`, `logged_in` or `cloudflare_access`, a visitor who is not allowed gets a refusal or the login page. The handler does not run, and a cached copy is not given to them.

**How.** The Gate decides at each request, in front of the cache. For a form or an API it decides before it looks at the size, the type or the content of the body.

**It holds when:**

- The site names who may open each page. A page without `only_for` or `cloudflare_access` is open to everyone.

**Your responsibility:**

- Whether this user may see or change this record. `only_for` knows the member type, not who owns an order.
- Who gets which member type, at login.
- Files that Cloudflare serves without the Worker, such as those in `static/` and `public/`, and pages made at build time. The Gate does not see requests for them.

**In the code:** [`crates/hermet/src/runtime.rs`](../crates/hermet/src/runtime.rs)

**Tests:**

- [`examples/knowledge-base/tests/only-for.py`](../examples/knowledge-base/tests/only-for.py): Guests, members of another type and members who are allowed call APIs; the handlers count how often they ran.
- [`examples/shop/tests/direct.cjs`](../examples/shop/tests/direct.cjs): Pages for members: a guest is sent to the login page, and each member type gets its own page.
- [`examples/shop/tests/islands.cjs`](../examples/shop/tests/islands.cjs): A member of another type gets 403 for a page, and its Server Islands do not run.
- [`examples/access-checks/tests/verify.mjs`](../examples/access-checks/tests/verify.mjs): Tokens of Cloudflare Access that are missing, changed, expired, or for another application.

**Not verified:**

- These tests run in CI on a local Worker, not on Cloudflare.

<a id="other-sites"></a>
### Another website cannot send a visitor's form or call the site's private APIs

`other-sites` · Tests in CI

A POST that a browser sends to a form or an `Api::post` from a page of another site gets 403 before the handler runs. So does a request to an `Api::get` that is answered for each visitor: a path alone, `logged_in(…)`, `only_for(…)` and `cloudflare_access(…)`.

**How.** The Gate reads `Sec-Fetch-Site`, or `Origin` where a browser does not send it. A body over 64 KiB is refused, also when the request does not say how long it is.

**It holds when:**

- The visitor's browser sends one of the two headers with a form. A request with neither passes, because a form in a current browser always comes with one.

**Your responsibility:**

- Check the values in the body: prices, quantities, IDs.
- Do not change data when a page or an `Api::get` is only read.
- Webhooks are for other servers. They are accepted by their signature, and not by this rule.

**Known limits:**

- An `Api::get` at `shared(…)` or `bundled(…)` is public, like `robots.txt` or `sitemap.xml`. It answers requests from other sites too. Its answer is the same for everyone, and its handler has no session, cookie or query.

**In the code:** [`crates/hermet/src/http.rs`](../crates/hermet/src/http.rs)

**Tests:**

- [`crates/hermet/src/http.rs`](../crates/hermet/src/http.rs): A table of methods, `Sec-Fetch-Site` and `Origin`, with who passes.
- [`examples/shop/tests/forms.cjs`](../examples/shop/tests/forms.cjs): A page on another site sends the shop's form in a browser, and the cart does not grow.
- [`examples/knowledge-base/tests/only-for.py`](../examples/knowledge-base/tests/only-for.py): An `Api::post` and an `Api::get` at `only_for(…)`, called from another site with the cookie of a member who is allowed.
- [`examples/shop/tests/body-limit.cjs`](../examples/shop/tests/body-limit.cjs): Bodies over the limit, with a length and without one. CI does not run it: it is run by hand.

**Not verified:**

- The browser test runs in Chromium only.

<a id="escaping"></a>
### Text from data stays text

`escaping` · Tests in CI

Text that a template puts into HTML cannot add a tag, an attribute or a script to the page.

**How.** The template macro knows where each value goes and escapes it for that place. `href` and `src` take a `Url` and not a string. HTML from data is taken only as `TrustedHtml`, after a check against a list of allowed tags and attributes.

**It holds when:**

- HTML is made by templates. An API that answers JSON or text does not go through them.

**Your responsibility:**

- What a link says and where it leads. A `Url` can point to any https site.

**In the code:** [`crates/hermet/src/value.rs`](../crates/hermet/src/value.rs), [`crates/hermet-syntax/src/trusted.rs`](../crates/hermet-syntax/src/trusted.rs)

**Tests:**

- [`crates/hermet/tests/template.rs`](../crates/hermet/tests/template.rs): Values with tags and quotes in text and in attributes.
- [`crates/hermet/tests/v11_browser.cjs`](../crates/hermet/tests/v11_browser.cjs): 20,000 generated cases, rendered with harmless and with hostile values: Chromium must build the same elements from both.
- [`crates/hermet-syntax/tests/trusted_browser.cjs`](../crates/hermet-syntax/tests/trusted_browser.cjs): 60,000 generated pieces of HTML: Chromium must read what passed as the check did. CI does not run it: it is run by hand.

**Not verified:**

- The comparison with a browser runs in Chromium only.

<a id="page-scripts"></a>
### Only the scripts of the build run in a page

`page-scripts` · Tests in CI

A page is sent with a Content-Security-Policy that names each script and each style by its hash, and the browser refuses the others. Trusted Types stop a script from making HTML out of a string.

**How.** The build writes the policy from the scripts it finds, and refuses event handlers such as `onclick`, a `<script>` in a page, and calls such as `innerHTML` in a Client Island.

**It holds when:**

- The browser supports Content-Security-Policy. Trusted Types are a second protection where the browser has them.

**Your responsibility:**

- What your own scripts and the libraries in them do. The policy lets them run.
- What you allow yourself, such as a host in `form_redirects` or Cloudflare Web Analytics.

**Known limits:**

- Pages that the Worker renders share one policy for the site, so a script of one page is allowed on the others.

**In the code:** [`crates/hermet-build/src/lib.rs`](../crates/hermet-build/src/lib.rs)

**Tests:**

- [`examples/markdown/tests/browser.cjs`](../examples/markdown/tests/browser.cjs): Chromium stops a script that the policy of the page does not name.
- [`crates/hermet-syntax/src/prerender.rs`](../crates/hermet-syntax/src/prerender.rs): A generated page is not published without its policy.
- [`crates/hermet-build/tests/sw_policy_browser.cjs`](../crates/hermet-build/tests/sw_policy_browser.cjs): On a site with a Service Worker, another script cannot take its Trusted Types policy, and `innerHTML` still refuses a string.

**Not verified:**

- The headers that arrive from Cloudflare are not checked for each release.

<a id="dependencies"></a>
### Known vulnerabilities in dependencies

`dependencies` · **Not verified**

Hermet claims no protection here yet. CI limits which crates Hermet may use, but nothing compares them with a list of known vulnerabilities.

**How.** The list of crates is in `scripts/check-deps.cjs`, and the versions are in the lock files.

**Your responsibility:**

- The crates and JavaScript that your site adds.

**In the code:** [`scripts/check-deps.cjs`](../scripts/check-deps.cjs)

**Not verified:**

- Whether a dependency has a known vulnerability.

## What Hermet does not protect

- A mistake in the site's own code that no type or build check is about.
- Personal data that a site puts into its shared data.
- Cloudflare itself, and the settings of the account: who can deploy, the policies of Cloudflare Access, the rules of the firewall.
- A visitor's device or account that someone else already controls.
- A flood of requests. `Limit` counts requests for a form or an API that the site chose, and is no defense for the whole site.
- `hermet dev`. It is for your own machine, and is less strict than Cloudflare in places.
