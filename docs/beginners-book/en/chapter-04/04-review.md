## Chapter 4 review — “Can we give out the address yet?”

A sample bookmark has arrived from the printer. On the front there’s a passage from a book Aki picked out. On the back there’s a map of the store and its business hours. Beside the map, there’s one space left blank. “I’d like to put the store’s address here. Can we give it out yet?”

We could read both the profile and the hours on our own computers. Even so, let’s leave that space blank for now. Walk through what someone who gets a bookmark will see, and you’ll find a few things we still want to work on.

### Through the eyes of someone who gets a bookmark

The first thing they’ll open is the URL printed on the bookmark. Print the local address that appeared in our terminal and they won’t get to the bookstore. We need a URL anyone can use, one that the person publishing the site has checked.

Next, they might click “View business hours.” We’ve tried that much ourselves. What if they’re curious about the store and click “About” farther down? They’ll find a sentence telling them the page was created at build time. What were they hoping to find out on their first visit to the store?

Back on the home page, below the greeting, there are instructions for the person building the site, a button that makes a number go up, and a line showing the time in UTC. All of these gave us useful clues as we worked. None of them were written for customers.

That’s how much ground there is between getting the new greeting to display properly and having a site ready to introduce the whole store. It only takes one click on a link on your own computer to spot a sentence like that one on the About page.

### Through the eyes of someone looking after the store

On the day we announce the site, we can expect more visits than usual. If there’s other work on the same account, we’ll have to include its usage that day, too. When you talk to the person who chooses the plan, give them separate figures for the usual number of requests and the extra requests you expect from the announcement. That makes it easier to revise the estimate.

Mention that Hidamari Books was built with Hermet, too. Hermet always uses Workers Caching. Going by the official pricing table, on a paid plan both static assets like the business hours and calls from the Gate to the Renderer count at the regular rate. The documentation didn’t say how they count toward the daily limit on the free plan. Being clear about what we don’t know is part of making an estimate.

Whoever does the update checks both the destination account and the name of the Worker. You can go over the destination one character at a time without showing your API token to the person next to you. All you need in the notes you use for your discussion is which store you’re working on and what you intend to do.

And before you send anything, read it once more to make sure it’s okay to publish. With Hermet’s defaults, anyone can open the version URL for each version, too. Even if you fix something after sending it, someone might read it through a URL pointing to the earlier version. “I can always fix it later” is a poor reason to publish.

### Check your understanding

1. Aki wants to change the spelling of the name on the profile from “あき” to “秋” (both read “Aki”). Do we have to change the name of the bookstore Worker, too?
2. Suppose that on a particular day, 70,000 requests for other work on the same account already count toward Workers Free, and we expect another 40,000 for the bookstore. How would you explain your estimate for the day?
3. Someone you’re working with says, “I can’t tell which account you selected. Send me the API token.” What should you check?
4. `hermet check --deploy` found no problems. If someone opens the live site now, will they see the greeting you just edited?
5. The records for the day we sent out a reading group announcement show that the Worker ran successfully. Can we say, “Now we know everyone could read the correct business hours”?
6. You accidentally left a personal phone number in the greeting when you published it. You corrected it immediately, published again, and checked that the number was gone at the URL on the bookmark. Can you say for sure that no one can read it anymore?
7. A friend tells you, “Static assets are free, with no limit on requests. No matter how many people look at the hours, it won’t cost a thing.” Does that apply as is to Hidamari Books?

### Answers and explanations

1. The profile is text on the home page. You can edit it there and leave the Worker name in `cloudflare.rs` alone. The name you use to introduce yourself in the store and the name you use to choose where to send updates each have their own job.
2. That’s 110,000 requests altogether, or 10,000 over the daily allowance of 100,000 in the documentation we used for this chapter. If you assume you can stay on the free plan and automatically pay for the extra requests to keep going, someone trying to find the closing time might be unable to open the page. Check the current terms before making the announcement.
3. Compare account IDs with the people responsible to identify the destination. Then check whether the person doing the work has permission for the actions they need to take there. Don’t send the secret string.
4. The command ran a local check. You haven’t sent any changes to the live site. Even when the page changes on your own computer, you still need to check it separately at the URL you’ll give readers.
5. Say a customer mistypes one character in the address and the Worker runs to completion, returning a 404. The execution succeeded, but the customer didn’t get the hours. Even if the right page arrives, the counts won’t tell you if you typed the wrong time. Follow the link in the announcement and read the hours it actually gives.
6. No. With Hermet’s defaults, version URLs are enabled and anyone can open them. Someone who knows the URL for the version with the phone number might still be able to read that version after you publish again. The documentation didn’t say how long URLs for older versions stay accessible. Tell the person who manages the site and discuss what to do about that version. The best way to avoid a repeat is to have more people read the page before you send it.
7. It doesn’t apply as is. Hermet adds a setting that means sites built with Hermet always use Workers Caching. According to the documentation, for a Worker with Workers Caching enabled, even requests for normally free static assets count at the regular rate. (The documentation makes no separate provision for cases like Hermet’s, where the cache is split by entry point.) There’s no official explanation of how these requests count toward the daily limit on the free plan. Some pages simply say static assets are free. When working out costs, read the notes to the pricing table and the caching page together.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 4-1 | User, member | The person who signs in and how that person relates to an account they’ve joined |
| 4-1 | Account | Where the bookstore’s services and payments are managed together |
| 4-1 | Dashboard | The screen where you choose an account and check settings and usage |
| 4-2 | Plan | A combination of prices and terms for using Workers |
| 4-2 | Workers Free, Workers Paid | Distinguish a daily limit from the amount included in a monthly base fee |
| 4-2 | Static asset | A file prepared in advance, like the HTML for the business hours |
| 4-2 | Workers Caching | A feature that saves Worker responses for reuse. Hermet sites always use it, which affects how charges are calculated. |
| 4-2 | Gate, Renderer | The entry point in Hermet’s Worker that receives requests first and the one that makes HTML that’s the same for everyone |
| 4-2 | UTC | A common time standard worldwide. The free daily allowance resets at midnight UTC (9 a.m. in Japan). |
| 4-2 | CPU time | Time the Worker spent actively processing |
| 4-2 | Millisecond | One thousandth of a second, shown as `ms` in the table |
| 4-3 | Account ID | The string that specifies whether to send the site to the store or the practice space |
| 4-3 | Permissions | Which actions you’re allowed to take and where |
| 4-3 | API | A way for a program to ask another program to do a job in a set format |
| 4-3 | API token, least privilege | A secret value for authorized actions. Allow only what the job requires. |
| 4-3 | Environment variable | A way to pass a value by name from outside the source files when running a program |
| 4-4 | Compatibility date | The cutoff for changes that take effect by date |
| 4-4 | Mode, `--mode` | A named group of settings and the option for choosing it by name |
| 4-5 | `--deploy`, `hermet deploy` | An option that adds checks and the command that actually sends the site |
| 4-6 | workers.dev, subdomain | The shared part of the hostname and the part distinguished by adding a name to its left |
| 4-6 | Version URL | A URL to open a specific version. Enabled by default in Hermet and accessible to anyone. |
| 4-7 | Redeployment | Deploying again to deliver a change |
| 4-7 | Worker version | A snapshot of the program, settings, files sent along with them, and more |
| 4-8 | Metrics | Measurements that tell you how a Worker is running |
| 4-8 | Requests | Where you see how many requests a Worker received. You can’t tell how many people there were. |

### On to the next chapter

In this chapter, you’ve made it all the way to the step just before you say, “Let’s publish.” Which account and which Worker will you send the site to? What goes along with it, and who can open it? Whose permissions will you use, and what do they allow? Once you’ve sent it, what can the numbers tell you, and what can’t they tell you? With your local bookstore in front of you, you can now explain all four to Aki in your own words. We haven’t sent anything to Cloudflare yet. When the day comes, you’ll find the steps together in the sidebar in 4-7.

If a friend asks, “What’s the person who runs that bookstore like?” you’ve got an answer ready on the local home page. When you publish, give your friend the same URL you’ll print on the bookmarks.

We’ll use the local bookstore you’ve kept for the next exercise. You’ve put the original greeting, “I’ll help you pick out your first book,” back on the home page and stopped the local server. In the next chapter, we’ll put that line together again from Rust values. It sounds like Aki already has another favor to ask.

Next up — Chapter 5 — Displaying data in HTML
