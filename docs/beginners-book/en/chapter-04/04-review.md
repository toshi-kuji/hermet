## Chapter 4 review — “Can we give out the address yet?”

A sample bookmark has arrived from the printer with a blank space beside the map for the website URL. Aki asks, “Can we print the store’s address here and announce it now?”

Although both Aki’s profile and the business hours work locally, keep the URL blank for now. Review the remaining gaps from both a visitor’s perspective and an operator’s perspective.

### Remaining issues from a visitor’s perspective

- **Local URLs cannot be shared**: `127.0.0.1` only works on your computer; printed bookmarks require a verified public URL.
- **Starter template elements remain**: Developer instructions, the sample counter button, and the UTC timestamp still appear on `/`, and `/about` still displays build boilerplate.
- **Verify all reachable links, not just the edited line**: Hold off on publishing until every linked page is ready for visitors.

### Pre-launch checks from an operator’s perspective

- **Account-wide traffic estimates**: Separate baseline traffic from other Workers on the same account from expected announcement traffic. Note that Hermet always uses Workers Caching—under paid-plan tables, static assets and the Gate’s calls to the Shared Renderer count at normal rates, while free-plan counting is undocumented.
- **Separate destination from secrets**: Verify both the account ID and Worker name (`hidamari`), and never share an API token to confirm which account is selected.
- **Version URL exposure**: Because Hermet enables public version URLs (`preview URLs`) by default, “we can fix it after deploying” is not safe—remove all non-public data before deploying.

### Check your understanding

1. Aki wants to change the spelling of their name in the profile from “あき” to “秋”. Do you also need to rename the Worker in `cloudflare.rs`?
2. Suppose other Workers on the same account use 70,000 requests/day and Hidamari Books is estimated at 40,000 requests/day under Workers Free. How should you report this estimate?
3. A collaborator says, “I’m not sure which account you picked—send me your API token.” What should you check instead?
4. `hermet check --deploy` returned `No problems`. If someone opens the live site now, will they see your updated greeting?
5. Dashboard metrics on announcement day show rising `Success` counts and `0` `Errors`. Can you conclude everyone read the correct business hours?
6. You accidentally deployed a personal phone number, immediately removed it, redeployed, and confirmed it disappeared from the bookmark URL. Can you be sure no one can read it anymore?
7. Does the claim “Static assets are free and unlimited, so the business hours page costs nothing no matter how many views it gets” apply as-is to Hidamari Books?

### Answers and explanations

1. **No**. The profile is page text in `src/pages/home.html`; the Worker name (`hidamari`) in `cloudflare.rs` is an independent Cloudflare identifier.
2. **Total is 110,000 requests—10,000 over the 100,000/day free allowance**. Workers Free does not auto-bill overages and instead returns error 1027, which could block visitors from reading business hours; review plan terms before announcing.
3. **Never send the API token**. Compare account IDs to confirm the destination and separately verify the collaborator’s permissions for that account.
4. **No**. `hermet check --deploy` runs only local checks and sends nothing to Cloudflare. Updating the live site requires running `hermet deploy` and verifying at the public URL.
5. **No**. `Success` includes `404` responses and client disconnects, and wording errors (such as omitting “on Fridays”) still return HTTP `200`. Follow the links yourself and read the actual page text.
6. **No**. Hermet enables public version URLs by default, so anyone with the prior version’s URL may still be able to read it even after redeployment (retention duration is undocumented). Notify the site administrator to handle that version, and review content before deploying.
7. **Not as-is**. Hermet always enables Workers Caching, under which official paid-plan pricing counts static asset requests at the regular rate (mixed per-entry-point caching is undocumented, as is free-plan counting). Always read the pricing footnotes and Workers Caching docs together.

### Key terms

| First seen | Term | Summary |
|---|---|---|
| 4-1 | User, member | Individual who signs in to Cloudflare and a user belonging to an account |
| 4-1 | Account | Unit managing services, settings, and billing together |
| 4-1 | Dashboard | Cloudflare web UI for selecting accounts and inspecting settings and usage |
| 4-2 | Plan | Combination of pricing and terms for Workers |
| 4-2 | Workers Free, Workers Paid | Daily-capped free plan vs. monthly base-fee + usage-based paid plan |
| 4-2 | Static asset | Pre-built file such as prerendered HTML or JS served directly |
| 4-2 | Workers Caching | Response caching feature always enabled on Hermet sites |
| 4-2 | Gate, Shared Renderer | Entry points inside a Hermet Worker for incoming requests and shared HTML rendering |
| 4-2 | UTC | Global time standard (Workers Free resets daily at midnight UTC / 9 a.m. JST) |
| 4-2 | CPU time | Time actively executing Worker code (excludes I/O wait time) |
| 4-2 | Millisecond | One thousandth of a second (`ms`) |
| 4-3 | Account ID | String uniquely identifying a target Cloudflare account |
| 4-3 | Permissions | Rules specifying which actions are allowed on which account |
| 4-3 | API | Standardized interface for one program to request actions from another |
| 4-3 | API token, least privilege | Secret credential for API calls, scoped to only the minimum required actions |
| 4-3 | Environment variable | Named runtime value passed from outside source files |
| 4-4 | Compatibility date | Cutoff date controlling which date-gated Workers platform changes apply |
| 4-4 | Mode, `--mode` | Named configuration profile and the CLI option to select it |
| 4-5 | `--deploy`, `hermet deploy` | Option adding pre-deploy checks vs. command that deploys to Cloudflare |
| 4-6 | workers.dev, subdomain | Shared Cloudflare Worker hostname and dot-separated account prefix |
| 4-6 | Version URL | URL pointing to a specific Worker version (enabled and public by default in Hermet) |
| 4-7 | Redeployment | Deploying updated local changes to an already published site |
| 4-7 | Worker version | Snapshot of Worker code, settings, and assets at a point in time |
| 4-8 | Metrics | Measurements tracking Worker runtime behavior |
| 4-8 | Requests | Dashboard request counts (`Total`, `Success`, `Errors`) |

### You’ve reached the first milestone

By this point, you have built a website, run it locally, and learned what to check before publishing it.

You’ve run the site locally without publishing it. Before publishing, remove the developer instructions and demo controls, then check every page visitors can reach. When you’re ready, see [“For the person who actually publishes” in 4-7](04-07.md#sidebar-—-for-the-person-who-actually-publishes).

If your goal was to understand how a website works, you’ve reached that goal.

### On to the next chapter

In this chapter, you organized every prerequisite for publishing—target account and Worker name, pricing and limits, permissions, published files, `workers.dev` URLs, redeployment steps, and dashboard metrics. Your local `src/pages/home.html` is back to the original greeting and `hermet dev` is stopped.

In the next chapter, you will rebuild this greeting and store data in Rust structs and render them into HTML templates.

Next up — Chapter 5 — Displaying data in HTML
