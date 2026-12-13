## Chapter 26 review — A day that started with a bookmark

Tanaka started by opening the `/account` they’d bookmarked in the browser. There was one person’s row in the member table. Even so, the first thing that came back was a screen asking for an email address.

Then Suzuki got a row in the store’s table too. This time the two of them saw different names in the same spot on the same `/club`. On Suzuki’s first visit we got a `HIT`. We took the shared part we’d made for Tanaka off the shelf, but the name and address were Suzuki’s. Even with two members now, we had no trouble telling who was who.

To tell them apart we didn’t have to count the people in the table or check which link they came from. We relied on knowing whose visit we could carry on from with the request that had just arrived. From there we had a few rules to follow.

### Our notes in four lines

| What we want to check at the store | Where to look on our computer |
|---|---|
| Which member did we welcome this person as? | The user ID and membership category we get from `of` in `src/members.rs` |
| Can this membership category come through here? | In `src/manifest.rs`, `.only_for` on the page or form and `.members` in `.sessions` |
| Whose name and address do we show? | The session passed to `who` in `src/pages/account.rs` |
| Did the shared part everyone uses come off the shelf? | `x-hermet-renderer-cache` in Network. The `Cache-Control` we send to the browser is always `private, no-store` |

Now we can add where to look in the store’s program to the three sheets we laid out on the desk. The first place to look when we can’t get to the page we want will be different from the first place to look when we’ve opened a page and the name is wrong. If you can’t get there, start with the short message on screen and the status code to tell which one you have out of `302`, `401`, `403` and `500`.

### Check your understanding

1. Tanaka’s a member, but sometimes we welcome them as a guest. Has Tanaka’s row disappeared from the member table? What other reasons can you think of?
2. Even though we set things up to go to `/account` after sign-in, we got to `/club`. What did the bookstore receive along the way?
3. We’re changing the reading group time to 4 p.m. for all members. Do we have to change the function that makes the greeting too?
4. While we had the entrance for staff set up, we tried taking out the directions to sign-in. What determined whether we returned `401` or `403` to someone who asked for `/staff`?
5. After opening a page as a regular member, you signed out from another tab. There’s still a members-only button on the original tab. Where in the store’s program do we check membership again?

### Answers and explanations

1. Tanaka might have signed out yesterday and stayed signed out, for instance. The session could have expired, or they could be using a different profile from usual. None of these requires taking the member row out of the table.
2. It got `/club`, the place we first asked for, as the value of `next`. The sign-in screen is a shared part that’s the same for everyone, so the browser read the destination from the URL, put it in a field hidden from view, and sent it along when we requested an email.
3. In our case we’ll change the time in `src/pages/account.html`. Since `/club` is a page with `.until_deploy()`, on the live site we’ll get a fresh shared part when we next deploy. The job of `who` is to make the greeting for that person. We’re keeping both the name and the address we pass in. Things change if we decide to read the time from a database so Aki can change it from an admin screen. The `load` for a page with `.until_deploy()` can’t receive the tools for reading a database. As we saw in Chapter 10, we’ll have to choose again between making the page every time and using a copy for a set number of seconds.
4. It depended on whether we could treat this request as a continuation of a signed-in member’s visit. If we couldn’t, we got `401` (or `302` if we had a sign-in destination). If we could, but their membership category wasn’t in the square brackets for `/staff`, we got `403`. Taking out the line with the destination changed only the reply to Suzuki, who was a guest.
5. At the form’s destination. We added `.only_for([MEMBER])` to the registration for `/visit` too. Just seeing the button in the original tab won’t get us as far as the function that accepts the form.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 26-1 | Guest | A visitor whose current request we can’t treat as a continuation of a signed-in visit |
| 26-2 | .only_for() | Method for specifying which membership categories can use that entrance |
| 26-3 | next | Name of the field that tells us where someone wants to go back to after this sign-in |
| 26-3 | `type="hidden"` | Keeps a field out of sight on screen and includes its value when the form is sent |
| 26-3 | new in JavaScript | A way to make a new instance of the type we specify |
| 26-3 | URLSearchParams | Browser tool for working with names and values in a query string |
| 26-3 | location.search | Where we can read the query string of the URL we have open, including the initial question mark |
| 26-3 | .get() on URLSearchParams | Method for reading the first value for a given name |
| 26-6 | 302 | Number asking the browser to open a different location this time |
| 26-6 | .guest_redirect() | Method for deciding where to direct guests when they open a page for members |
| 26-6 | 401 | Number telling us we haven’t been able to verify someone’s identity as required for this request |
| 26-6 | 403 | Number telling us we know who someone is but can’t grant that request. We first saw it in Chapter 15 |
| 26-7 | `#[cfg(...)]` | Includes what follows in compilation only when the given condition holds |
| 26-7 | target_arch | Setting that tells us what kind of target we’re building for |

### Cleaning up for the next chapter

In the next chapter we’ll clear the table we used for the reading group and lay out our favorite books. If we leave the reading group lines in place when we add stars, we’ll have more to compare when we check the two screens against each other next chapter. Let’s take out the reading group parts here to make it easier to see which changes affected the stars. You can revisit the finished reading group project in your local sample `samples/chapter-26/signin`. The sample uses Japanese for the reading group notice and the greeting. In the `bookshop/signin` you’ve been working in, leave the server stopped and put these four places back the way they were.

- In `src/pages/home.html`, remove the three lines of the “View the reading group notice” form we added at the end.
- In `src/manifest.rs`, remove the two lines registering `/club` and `/visit`. Keep `/account` and `/logout`.
- In `src/members.rs`, remove just the `visit` function we added at the end, starting with the line that begins with `#[cfg` right above it. If you’ve already removed the registration for `/visit`, the checks won’t stop you here.
- Restore `src/pages/account.html` to the contents of last chapter’s sample `samples/chapter-25/signin/src/pages/account.html`. Check five places, `lang` (already `"en"` in our version), `title`, `h1`, `h2` and the explanation below the `h2`. Leave the greeting in `who` as it is.

Once `hermet check --full --mode local` passes in `signin`, you’re ready. We won’t be deleting the member table or any local records. We’ll use both Tanaka’s and Suzuki’s rows just as they are in the next chapter.

### On to the next chapter

We could give every member the same line saying “Saturday at 3 p.m.” We took the greeting and address out of each visitor’s session one person at a time. Both were questions of who should see information the bookstore already had.

Now the customer’s going to leave something at the bookstore. When Tanaka puts a star on a book they’d like to take another look at tonight, is it OK for Suzuki to see that star too when they open the same book?

Next up — Chapter 27 — Working with each member’s own data
