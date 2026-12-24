+++
description = "What a file can hold: CommonMark, tables, footnotes and code blocks"
order = 2
+++

# Writing a page

The title of this page is its first heading, as the block at the top gives none.

## A table

| Column | Left | Center | Right |
|--------|:-----|:------:|------:|
| one    | a    | b      | 1     |
| two    | c    | d      | 22    |

## A code block

```rust
fn main() {
    println!("<converted> & escaped");
}
```

## A footnote

The build checks every link[^links], and reads no HTML.[^html]

[^links]: A link to a heading that no page has stops the build, with the file and the line.

[^html]: Write it in Markdown, or make the page a page of the site's own.

## Images

![Architecture overview](/images/diagram-wide.svg)

![Plain icon](/images/plain.svg)

