## Appendix B — Ownership, borrowing, and lifetimes in pictures

Remember wanting to display the owner’s name in two places, only for Rust to tell you the value had already moved? Let’s use that same little name, “Aki,” to draw what moves and how long we can still read it.

| Where you’re stuck | See | First line to find |
|---|---|---|
| Once I pass a value on, I can’t use the old name. | Figure B-1 | Where you assigned a `String` to another variable |
| I need the same text in two places. | Figure B-2 | Where you decide whether to borrow the text to read it or keep two independent copies |
| I can’t change the original text while it’s borrowed. | Figure B-3 | The last line that reads the text you borrowed earlier |
| Rust stops me when I return borrowed text from a function. | Figure B-4 | Where you can see what you borrowed from and where you’ll use it outside the function |

Try the Rust examples below one at a time in `sign.rs`. As in “Keep a working file handy” in Appendix A, once `rustc --edition=2021 sign.rs` succeeds, run `./sign`.

### Hand over a single sign

```rust
fn main() {
    let name = String::from("Aki");
    let sign = name;
    println!("{}", sign);
}
```

```text
Just created       name ─────────────→ “Aki”
                                         ↑
After the handoff  name is unusable      │
                   sign ─────────────────┘
```

Figure B-1  Who owns the one String at each point?

Before `let sign = name;`, the owner was `name`. Afterward, it’s `sign`. On the `println!` line, `sign` is the name you can use. This prints “Aki.”

Change just that last `sign` to `name` and compile again. We got `E0382`. Once you’ve found the attempted use, work upward from there to see where the contents of `name` went. Even when you’re still in the part of the program where the name `name` is in scope, it may have nothing left to give you. Change it back to `sign` after you try it.

#### Sidebar — Why can I still use an integer after passing it on?

```rust
fn main() {
    let count: u32 = 2;
    let shown = count;
    println!("{}  {}", count, shown);
}
```

This prints `2  2`. Rust uses **`Copy`** to mark types whose values are automatically copied when you pass them on, leaving the original available. Like `Debug` in Appendix A, it’s a trait. Whether a type has it depends on the type. The integer type `u32` has it. The type `String` doesn’t.

Copying the integer 2 takes almost no work. If a program silently copied a long string, you’d have a hard time spotting where all that work was happening. That’s why you write `clone` yourself when you want a copy of a `String`. The `=` alone can’t tell you whether you’ll be able to use both variables afterward. Look at the type of the value on the right, too.

### Use the same text in two places

```text
Borrow       name ── owns ─────→ “Aki”
                                   ↑
             sign ── borrows ──────┘

Clone        name ── owns ─────→ “Aki”
             sign ── owns ─────→ “Aki”
```

Figure B-2  Read a single value or own two separate ones

Imagine handing out a notice you made today and wanting to leave a copy with the staff. That’s the lower half of the diagram. Here’s how to get two independently owned strings.

```rust
fn main() {
    let name = String::from("Aki");
    let sign = name.clone();
    println!("{}  {}", name, sign);
}
```

We got `Aki  Aki`. Calling `clone` on a `String` prepares a second string so you can change one independently later. With a longer piece of text there’s more copying to do. If you can finish reading the text during a borrow, one string will do, as in the top half of the diagram.

The same distinction helps when making two views. If a field you’re passing text to has type `String`, the field takes ownership of the string. If one of the two can use a `&str` and you can finish reading it before handing off the original string, borrowing is an option.

#### How many Strings do you need to print two lines?

When someone asks you to “put the owner’s name in two places,” what exactly do you need two of? To print the name at the top and bottom of a receipt, you can read the name you already have twice. Let’s try borrowing the text just long enough to read it, as in the top half of Figure B-2.

```rust
fn main() {
    let name = String::from("Aki");
    let sign: &str = &name;
    println!("Served by {}", sign);
    println!("From {}", sign);
}
```

After using `sign` for the first line, you can still read “Aki” through the same `sign`. Two printed lines give us no reason to think the program held two `String` values for the name. Reading the same name as many times as needed is enough here.

If you want to keep today’s name after it changes, one solution is to take a copy with `clone` before the change. A borrowed reference owns no text of its own. A fresh read after the owner changes the text gives you the new name. And while the original borrow is still in use, the owner can’t change the text in the first place, as we’ll see in Figure B-3.

Suppose the store will start using a new name for the owner on notices next month, but today’s receipt should still carry today’s name. If you’ve already printed the receipt, the ink on the paper stays put. Things look different if printing will happen next month and you plan to keep only a reference to the owner’s name in the meantime.

Decide which day’s name you’ll need when you read it later. To preserve the current text, pass along the original string before it changes or give someone a copy. If you need the updated name, wait for the change to finish before reading it. Trying to keep a borrow of the same string in use while the owner edits it would make the two intervals in the next diagram overlap.

### Finish reading before you add text

We’ll read the name tag once, then add “-san,” a Japanese courtesy title, to the end. A **mutable reference** lets you change the value you borrow. You make one with `&mut`. To keep anyone else from reading or writing the same place while we use that reference, we’ll separate the earlier read from the later edit.

```rust
fn main() {
    let mut name = String::from("Aki");
    let sign: &str = &name;
    println!("{}", sign);

    let editable = &mut name;
    editable.push_str("-san");
    println!("{}", name);
}
```

The first `let mut name` lets us change the contents of `name` later. At `&name` we’re still just reading. Through `sign` we read the text borrowed as a `&str` and display “Aki.”

The `&mut name` in the second half is where we borrow to make an edit. The call `editable.push_str("-san")` appends “-san” to the owner’s string. That’s the last use of `editable`. At the end we can read “Aki-san” from the owner, `name`.

```text
       Read down the program       Borrow to read    Borrow to edit

       Borrow as sign                  ┌
       Print sign                      ┘ Last read

       Borrow as editable                                ┌
       Append “-san”                                     ┘ Last use

       Print from name
```

Figure B-3  Borrowing one string at different times

Try cutting the first `println!` line and using it to replace the final `println!` line. To read `sign` at the end, its borrow would have to reach across the intervening `push_str`. We got `E0502`, pointing at the line that tried to borrow for writing later. Put both print statements back where they were after you try it.

Moving the original string raises a similar problem. If you borrow through `sign` and try to move `name` to another variable before you’re through using `sign`, you’ll get `E0505`. For both edits and moves, first find the last use of the borrow.

| What you want to do while the same place is borrowed | How to decide |
|---|---|
| Let two people read | If both are only reading, they can borrow at the same time. |
| Let one person read and another add text | Finish using the first borrow before switching to the next person. |
| Hand over the whole value | Check that you’re done reading through any borrow of the value. |
| Keep the old text after editing the original | You need to own the old text separately. For a `String`, consider `clone` before editing. |

### How far can borrowed text travel?

This time we want the owner’s name on a sign if it’s available and the word “Owner” if the name is empty. We’ll lend the function two strings and ask for a reference to one of them in return.

The span over which a reference is valid is its **lifetime**. The original value needs to exist and stay available to borrow for as long as you use the reference. You may barely notice that when a function finishes reading everything inside its own body. Once you use borrowed data outside that function, where it came from matters.

```rust
fn choose<'a>(first: &'a str, second: &'a str) -> &'a str {
    if first.is_empty() { second } else { first }
}

fn main() {
    let name = String::from("Aki");
    {
        let other = String::from("Owner");
        let sign = choose(&name, &other);
        println!("{}", sign);
    }
    println!("{}", name);
}
```

The `<'a>` just after the name `choose` gives a lifetime the name `'a`. A **lifetime annotation** lets us write down how the lifetimes of references relate to one another. Write one apostrophe at the front of `'a` and leave it open at the end.

Trace the three occurrences of `&'a str` with your finger. The first two are the candidate strings. The one after the arrow is the answer. So the function can return a borrow from either candidate, we promise to use the answer within a span when we can borrow both. The two `String` values themselves can come into existence and go away at different times.

```text
                                         name       other
    Make “Aki” outside                     ┌
    Enter the inner {                      │
      Make “Owner”                         │            ┌
      Pick one with choose                 │            │ ← Can borrow both
      Print sign                           │            │
    Drop “Owner” at the inner }            │            ┘
    Print name again                       │
    Finish main                            ┘
```

Figure B-4  Use the answer while you can still read either choice

We got “Aki” twice. The first time, the function actually picked `name`, the longer-lived string. Would it be all right to wait until after the inner `}` to print `sign`, too?

What the caller can rely on is the first line of `choose`. It doesn’t say which string the function will pick. Try putting `let sign;` before the inner `{`, writing `sign = choose(&name, &other);` inside, and moving the line that prints `sign` past the inner `}`. We got `E0597`. The other candidate, `other`, doesn’t last that long. Go back to the order in the diagram, finishing with `sign` before dropping `other`.

Now try removing `<'a>` from the first line of the function and replacing all three occurrences of `&'a str` with `&str`. We got `E0106`. We’ve lost the relationship between the borrowed text coming out and the two inputs. Rust can fill in some common relationships between inputs and outputs on its own. Here we had two candidates, so we spelled out the relationship.

#### Take Figure B-4 one line farther

If you really need to use the sign after the inner `}`, one option is to move `other` outside as well. That keeps both candidates available to borrow from. But what if you have lots of candidates, need only one sign, and want to put the others away?

Keep the original `choose` and replace `main` with the following. We’ll make the selected text into a `String` for printing before leaving the inner block. We put an empty string in `name` so you can see which candidate wins.

```rust
fn main() {
    let name = String::from("");
    let sign;
    {
        let other = String::from("Owner");
        sign = String::from(choose(&name, &other));
    }
    println!("{}", sign);
}
```

The output is “Owner.” The reference returned by `choose` points to the `other` we made in the inner block. That’s also where `String::from` finished reading it. Outside the block, `sign` can still own the string it received even after `other` is gone. We left the `'a` in the first line of the function alone.

| Two similar assignments | What `sign` holds | To read it past the inner `}` |
|---|---|---|
| `sign = choose(&name, &other);` | A reference to the chosen candidate | Keep both candidates available to borrow. |
| `sign = String::from(choose(&name, &other));` | A `String` containing a copy of the selected text | It’s enough for `sign` itself to own the string until then. |

### Return a Hermet view from a function

In Chapter 5, `HomeView` had `message: &'static str` for the store name beside `owner_name: String` for the owner’s name. Both turn into words on the page. Only one is borrowed. Picture the moment `async fn load` finishes and Hermet receives the completed view.

The store name `"Hidamari Books"` is a string literal written into the program. The text stays around after we leave `load`. The `message` field can take a reference valid for as long as the program runs.

The owner’s name, meanwhile, is a `String` held by the `owner` we made inside `load`. Try to return a view that’s still borrowing `owner.name` and the local owner will be gone by the time someone outside the function wants to read the name. So we wrote `owner_name: owner.name,`, changing who owned the string just as in Figure B-1. Now the view can take the string out of the function with it.

Once we’ve made the string, we have no further use for that name inside `load`. This is even simpler than the example where we copied text for printing. Choosing `String` for a field doesn’t always mean you need `clone`.

#### Sidebar — Wasn’t “Aki” in the program, too?

With the original `let name: &str = "Aki";`, you can borrow the string literal “Aki.” In Chapter 5 we used `String::from(name)` to make a string owned by the store owner’s record. When you write `&owner.name`, it’s that newly created string you borrow. The screen says “Aki” either way, but you’re borrowing from different places.

### Five places to start when you’re stuck

| Code | What to check first |
|---|---|
| `E0382` | Did you already hand off the value you want to use? |
| `E0505` | Do you use a borrow after the point where you’re trying to move the original? |
| `E0502` | Are you still planning to read through a borrow of the place you’re trying to edit? |
| `E0597` | Are you trying to use a reference after the value you borrowed from is gone? |
| `E0106` | Can you tell from the function’s first line which inputs the result may borrow from? |

Before changing the code, find the line that first created the value and the last line that uses the borrow. Adding `'a` won’t postpone the moment a value goes away. If you’ll still need the text after the original is gone, reconsider who should own the text.
