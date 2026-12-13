## Chapter 39 review — Before we print 1,000 bookmarks

The proof of that bookmark with the cat on it is sitting on Aki’s desk. On the back, just below “See our Book of the Month,” is the store’s domain name.

“But there’s a different address at the top of the browser. Is that okay?”

By now you can tell Aki when it’s fine for those two names to differ. We were working on our own computer, checking whether we could put the store’s planned public name in the HTML and the list of pages. Before we print the bookmarks and hand them out, we’ll need to check the pages under the very name we’ll give customers.

### What we compared with the proof

| Where we looked | What we checked locally with our two pages |
|---|---|
| Browser tab | The first part of the title changed as we went between the Book of the Month and “About the store.” |
| `rel="canonical"` in the HTML | We got the same canonical URL for the same book even when we added a query string. |
| `/sitemap.xml` | When we made one more page at build time, we got one more entry in the list. |
| `/robots.txt` | We could read the address of the list, complete with the store’s domain name. |
| JSON-LD on the home page | The title and author’s name we show readers each appeared in the right field. |
| CSP in the response | We could see that our local settings didn’t allow the external JavaScript for Web Analytics. |

We found quite a few places to check which name we want to use. There are also things we haven’t touched yet.

- The store’s actual DNS records and the settings that decide which hostnames the Worker handles. Is there still a Route on the same hostname?
- Whether the `workers.dev` address and version URLs work after deployment. How will we handle the name with `www` on the old packing slips?
- The certificate covering the real hostname and the HTTPS page we open under that name. Do visitors who start with `http://` end up at `https://`?
- The information search engines gathered and the search results people actually saw.
- The Web Analytics settings and the measurements sent from the browser.

The bookstore in this book uses a domain name reserved for examples. Our local exercises didn’t give us a URL we can send to the printer or a count of actual customers.

### Check your understanding

1. We’ve set up a Worker to handle requests for `hidamari.example`. Does that alone tell us that requests for `www.hidamari.example` will reach the same Worker?
2. Once we’ve added `.public_origin()`, is everything ready to open the page over HTTPS under the name on the bookmark?
3. When we opened the page with the newsletter marker, the canonical URL didn’t include the marker. Why was it still in the browser’s address bar?
4. We could read the Book of the Month in the browser, yet it was missing from our first sitemap. Which setting did we revisit, and in which file?
5. Next month we’ll feature *Introduction to Cloudflare*. Where should we make the change so the book title in the HTML heading and the one in the JSON-LD agree?
6. The count under `Page views` was 100. Can we tell the store that 100 people read the page?
7. Suppose we add just `.domains(["hidamari.example"])` to the `Worker` in `cloudflare.rs` and deploy. What happens to the `workers.dev` address we could open before and the URLs for individual versions?

### Answers and explanations

1. No. Those are two different hostnames. With a Custom Domain, Cloudflare looks for an exact match with the hostname we specified.
2. No. We’ve told Hermet what value to use when building public URLs. We still need to check where the name points, whether the certificate is ready, and whether we can actually open the page under that name.
3. We put our preferred URL for the page in the HTML. We didn’t ask the browser to go to that URL instead.
4. We looked at the line registering `/` in `src/manifest.rs`. When we used `.until_deploy()` and waited for a request to make the page, it didn’t appear in the automatic list. We could prepare the contents at build time, so we switched to `.prerender()`.
5. Change the values you assign to `title` and `author` in `load` in `src/pages/home.rs`, then build again. The heading and the structured data both use the same book title we chose there.
6. That’s the number of times Web Analytics recorded a page opening. One person might open several pages, and some people might open a page without their views getting counted. We can’t tell how many people there were or whether they read to the end.
7. In the version of Hermet we’re using, a nonempty `domains` list disables `workers.dev` by default. Version URLs follow its lead and turn off too. To keep `workers.dev`, add `.workers_dev(true)`. That also turns version URLs back on, so if you don’t want them, add `.preview_urls(false)` as well. If you leave all these settings out, including `domains`, both are enabled and anyone can open them. Whichever addresses you leave open, the pages they return still use the name on the bookmark in their canonical URLs.

### Key terms

Here are 17 terms to turn to when you’re making decisions, from choosing a name to print to making sense of the numbers after you publish.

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

It’s a new month, and it’s time to change the store’s Book of the Month. While we’re trying out the new write-up, customers are still finding their way to the store with the bookmarks we handed out last month.

How and when should we switch to the next version we’ve checked locally while keeping the address we gave those customers? If we find a problem after the switch, where should we start looking, and how can we get customers back to a page they can read?

Next up — Chapter 40 — Deploying to production and keeping the site running
