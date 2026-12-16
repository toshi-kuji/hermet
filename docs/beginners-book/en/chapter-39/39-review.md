## Chapter 39 review — Before we print 1,000 bookmarks

The bookmark proof sits on Aki’s desk with the store’s custom domain printed beneath “See our Book of the Month.”

“But there’s a different address at the top of the browser. Is that okay?”

During local verification (`127.0.0.1:8787`), you verify that the planned public domain appears accurately across HTML, `sitemap.xml`, and `robots.txt`. Before printing and distributing bookmarks, you must verify HTTPS connectivity and page rendering directly under the live domain.

### Local checks vs. production checks

| Where we looked | What we checked locally with our two pages |
|---|---|
| Browser tab | The first part of the title changed between Book of the Month and “About the store.” |
| `rel="canonical"` in the HTML | The same canonical URL was emitted even with a query string attached. |
| `/sitemap.xml` | Switching a second page to `.prerender()` added a second entry automatically. |
| `/robots.txt` | Served the sitemap URL using the planned public domain. |
| JSON-LD on the home page | The visible book title and author name matched their respective fields. |
| CSP in the response | Confirmed the default local CSP does not allow the external Web Analytics script. |

The following items must be verified after deploying to production:

- Live DNS records, Worker hostname bindings, and any pre-existing Routes on the same hostname
- Post-deploy availability of `workers.dev` and version URLs, plus the redirect or routing policy for `www` from old packing slips
- An `Active` TLS certificate covering the real hostname, warning-free HTTPS loading, and `http://` to `https://` redirection
- Search engine crawling behavior and actual search result snippets
- Cloudflare Web Analytics activation and browser beacon delivery

This chapter used a reserved `.example` domain and did not perform live domain setup or collect production traffic data.

### Check your understanding

1. We’ve set up a Worker to handle requests for `hidamari.example`. Does that alone tell us that requests for `www.hidamari.example` will reach the same Worker?
2. Once we’ve added `.public_origin()`, is everything ready to open the page over HTTPS under the name on the bookmark?
3. When we opened the page with the newsletter marker, the canonical URL didn’t include the marker. Why was it still in the browser’s address bar?
4. We could read the Book of the Month in the browser, yet it was missing from our first sitemap. Which setting did we revisit, and in which file?
5. Next month we’ll feature *Introduction to Cloudflare*. Where should we make the change so the book title in the HTML heading and the one in the JSON-LD agree?
6. The count under `Page views` was 100. Can we tell the store that 100 people read the page?
7. Suppose we add just `.domains(["hidamari.example"])` to the `Worker` in `cloudflare.rs` and deploy. What happens to the `workers.dev` address we could open before and the URLs for individual versions?

### Answers and explanations

1. No. They are distinct hostnames, and Cloudflare Custom Domains match the specified hostname exactly.
2. No. `.public_origin()` only sets the base origin for generated HTML and sitemaps; DNS records, Custom Domain binding, TLS certificates, and live HTTPS checks are separate steps.
3. `<link rel="canonical">` is a hint for search engines, not an HTTP redirect, so the browser keeps the requested URL in the address bar.
4. The `/` registration line in `src/manifest.rs`. Because `.until_deploy()` renders on request, it was excluded from the automatic sitemap; changing it to `.prerender()` included it.
5. Update `title` and `author` in `load` inside `src/pages/home.rs` and rebuild. Both the HTML heading and the JSON-LD read from those same variables.
6. No. `Page views` counts measured page loads—one visitor can view multiple pages, and blocked scripts go uncounted—so it does not reveal unique headcount or reading completion.
7. In this pinned version of Hermet, specifying a nonempty `domains` list disables both `workers.dev` and version URLs (`preview_urls`) by default. Add `.workers_dev(true)` to keep `workers.dev`, and add `.preview_urls(false)` as well if you want version URLs disabled. Omitting `domains` leaves both enabled, and pages served from any open entry point still emit canonical URLs based on `public_origin`.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 39-1 | Custom domain | A domain name the store acquires and manages for its website |
| 39-1 | DNS record | An entry in DNS that pairs a name with the answer to a lookup |
| 39-2 | Route | A Cloudflare setting that sends a Worker only requests matching a hostname and path pattern. A matching Route takes precedence over a Custom Domain on the same hostname. |
| 39-2 | Custom Domain | A Cloudflare setting that lets a Worker handle every path on a specified hostname |
| 39-2 | Zone | A unit Cloudflare manages as a whole, such as a domain |
| 39-2 | CNAME | A type of DNS record that connects one name to another |
| 39-2 | Worker::domains | A setting that lists the hostnames to connect to a Worker at deployment. A nonempty list disables `workers.dev` and version URLs by default. |
| 39-3 | Mixed content | When a page opened over HTTPS tries to load something such as an image over unprotected HTTP |
| 39-4 | Canonical URL | The URL chosen to represent pages with the same or similar content |
| 39-4 | .public_origin() | The setting that specifies which origin to use when building public URLs |
| 39-5 | Sitemap | A file listing the URLs of pages you want people to find |
| 39-6 | Crawler | A program that follows links to gather information from websites |
| 39-6 | robots.txt | A file stating your preferences for crawling the website. It doesn’t tell search engines to leave pages out of search results. |
| 39-7 | Structured data | Data organized so programs can read what the fields mean and how they relate to one another |
| 39-7 | JSON-LD | A way to express data in JSON that ties the meaning of fields to shared conventions |
| 39-7 | Markup::json_ld | A function that turns the value you give it into a block of JSON-LD you can put on a page |
| 39-8 | Config::web_analytics | A Hermet setting that adds the source of the Web Analytics JavaScript to the list of sources the CSP allows |

### On to the next chapter

Public URL design and local verification are complete. In the next chapter, you will separate development and production environments with `--mode`, automate checks and deployments with GitHub Actions, and cover ongoing operations including logs, rollbacks, and `hermet update`.

Next up — Chapter 40 — Deploying to production and keeping the site running
