## Chapter 5 review — How the same “Aki” reaches the screen

If we put the screen we saw at the start of the chapter next to the one at the end, could you tell what changed? Both say, “I’m Aki, the owner. I’ll help you pick out your first book.” To a customer, they look exactly alike.

What’s changed is where we make the edit if the owner wants to change the name card from “Aki” to “AKI.” Open the template and you won’t find the letters “Aki” there anymore. There’s a marker left in the place where we want the name to go.

After comparing the screens, Aki said, “If it looks the same, that’s perfect. Nothing changes for the customers, and it’s just easier to update my name, right?” After trying both bold type and a signature, Aki was the one who decided to go back to the usual short greeting. When we want to use either of those again, we already know what to write and where.

### Work back from the blank, one step at a time

Let’s start at `{owner_name}`. Take off the braces and look for `owner_name`. You’ll find a field by that name in `HomeView`. What you can read there is that it takes a `String`. Even with the type in hand, you still don’t know whether it’s “Aki” or “AKI.”

Next, go to where we actually make the `HomeView`. In the line `owner_name: owner.name,`, the field for display is on the left of the colon and the value we give it is on the right. Follow the dot on the right and you’ll see we’re choosing the name field from the information we grouped together for one person.

Finally, go back to where we made `owner`. There’s `name: String::from(name),`. The `name` inside the parentheses was the variable we prepared a little farther up. Follow it back that far and at last you’ll come to “Aki” in double quotes.

```text
Blank on the page     {owner_name} (home.html)
                      ↓
Field for display     owner_name: owner.name,
                      ↓
One person’s form     name: String::from(name),
                      ↓
Variable              let name: &str = "Aki";
```

Figure 5-17  Trace the blank on the page back to the line where we wrote “Aki”

Remembering this order will help when you read a program for another store, too. You can pick out the spot where the words you’re curious about appear and trace back just the value that goes there, without following a long file line by line from the top.

### If you want to show the same name twice

Suppose you have one paper name card. To put a card in each of two envelopes and give them to two different people, you’ll need to make another card. But if you leave the card on the desk and copy the same name at the beginning and end of a letter, one card will do.

Those are exactly the two things we tried at the end of the chapter. Putting the card in the envelope is a move. Looking at the card on the desk to copy the name is borrowing. When we tried to give the same `owner.name` to two fields in Rust, we were trying to put one name card into two envelopes, and `E0382` stopped us. When we put `{owner_name}` in the template twice, the code that `hermet::template!` makes just borrowed the field to read it. One card was enough.

What we wanted was to read the same name in two places on the screen. If you get stuck, try saying out loud what you’re trying to make. “I want to give a value to two fields” and “I want to show it twice” lead you to try different things.

### Check your understanding

1. In `let name: &str = "Aki";`, which part is the name we gave the value so we could use it later, which is the type, and which is the text we actually want to display?
2. If we swap the name and note when we make an `Owner`, both are still `String` values. Can we count on a type check alone to catch the mix-up?
3. Just adding new fields to `HomeView` didn’t change the introduction. What did we need so that when we changed “Aki” to “AKI” in our experiment, the change showed up on the screen, too?
4. The band around a beginner’s book we recommend says “Start with `<p>`.” How would you write that in a Rust string so readers can see even the brackets of the tag? Assume we’re putting it in a blank inside a paragraph.
5. We borrow the text in `owner.name` to copy the signature and then give the name itself to another field. Why does doing those two jobs in the opposite order cause trouble?
6. The last line of `hermet check --full` says `No problems in the configuration or templates, but cargo check failed`. Can we say the check passed?

### Answers and explanations

#### 1 The value and the name we use for it

The name is `name`, the type is `&str`, and the text we want to show is “Aki.” The double quotes tell Rust where the string starts and ends.

#### 2 It passes the check but sounds odd when you read it

Both fields get a value of the specified type. Rust can’t tell a name from a note by meaning. Try putting a short word in the name field and a long sentence in the note field and reading the screen. That makes a switch easier to spot.

#### 3 Trace the place you edited

We replaced the name written directly in the template with `{owner_name}`. That decided where to show the value we supplied in Rust. Leave “Aki” in the HTML and those three letters will stay the same no matter how often you change the Rust value.

#### 4 The characters you want printed on the band

Write `Start with <p>`, brackets and all. With the template we used here, Hermet escapes HTML when it puts a string into a paragraph. If you write `&lt;` ahead of time, even the `&` inside it gets treated as text and customers will see all four characters of `&lt;`.

#### 5 When you can hand over the sheet

When we copy the signature, we still need to read the text we borrowed. Try to move the original `String` before then and you’re trying to change the owner in the middle of borrowing it to read. The check stops with `E0505`. Finish copying and wait until you’re done using the borrowed text to give it away.

#### 6 The two halves of the last line

No. The opening `No problems` refers to the configuration and templates Hermet checked. The second part, `but cargo check failed`, tells us the Rust compiler’s check stopped. Look for the `error[...]` line farther up and read the number and location. When our check passed, the last line was `No problems. Warnings: 0`.

### Key terms

| First seen | Term | A reminder |
|---|---|---|
| 5-1 | Variable | Gives a value a name so we can use it by that name |
| 5-1 | `let` | Rust’s word for saying we’re setting up a variable |
| 5-1 | Type annotation | Writing down the type to use |
| 5-1 | `String::from` | Here, a way to make a `String` from a string literal or other source |
| 5-1 | Integer | A number with no fractional part |
| 5-2 | Type inference | The compiler working out the type from what we’ve written |
| 5-3 | `&str` | A type for borrowing all or part of a string to read it |
| 5-3 | String slice | The name you’ll see for `&str` in the official documentation |
| 5-3 | `'static` | Here, specifies that we can borrow and read something for as long as the program runs |
| 5-4 | View | Values grouped together to display a screen or component |
| 5-5 | Macro | A Rust mechanism that generates code during compilation from instructions we give it |
| 5-6 | Character reference | A way to specify a character in HTML by name or number |
| 5-6 | HTML escaping | Changing symbols with special meanings in HTML into forms we can display as characters |
| 5-7 | Ownership | The system for deciding who holds a value and when to clean up after it |
| 5-7 | Move | A change in who owns a value |
| 5-7 | Borrowing | Using a value temporarily without changing its owner. The `&` we use for this marks a reference (3-7). |

### On to the next chapter

We’ve put one person’s name and note together on a single card. We decide the name in one place and can show it in as many places as we like. As for the “name next to the books” Aki asked for in 5-1, we now have that name ready to read in `Owner`. What’s missing is the shelf to put the books on.

Aki has picked out two books and handed them to us. To group a title, an author, and a price for one book, it looks like we can use what we learned making the introduction card. But how do we line up books on one page when we don’t know how many will come in each week? Next week we might not get a single recommendation.

Next up — Chapter 6 — Building a list page
