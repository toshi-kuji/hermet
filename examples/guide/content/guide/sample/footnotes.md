# Footnotes in a converted page

This page is written for the sample. It is not part of the workers-rs guide. It shows that a Markdown page with footnotes goes through the allowlist of trusted HTML.

A footnote is a number in the text[^first]. Select it to go to the note at the end of the page, and select the arrow after the note to come back. A page can have more than one[^second].

## What the render program changes

fhl writes each footnote with an `id`, a link to the note, a link back, and a `role` that tells a screen reader which is which. Hermet adds the `c-` prefix to the ids and to the links (`hermet::rewrite_content_anchors`), and the render program writes two numeric character references as the characters themselves. Hermet then checks the result.

## Headings in other scripts

A converter makes the `id` of a heading from its text, so the `id` holds the characters of the heading. Hermet adds the `c-` prefix to each `id` and to each link that names it. The links below lead to the three headings after them, first as links inside this page and then as links that name the page.

- In this page: [the Japanese heading](#日本語の見出し), [the heading with an emoji](#call-us-%EF%B8%8F), [the Devanagari heading](#हिन्दी-शीर्षक)
- With the page's path: [the Japanese heading](footnotes.md#日本語の見出し), [the heading with an emoji](footnotes.md#call-us-%EF%B8%8F), [the Devanagari heading](footnotes.md#हिन्दी-शीर्षक)

### 日本語の見出し

A heading in Japanese.

### Call us ☎️

A heading that ends with an emoji.

### हिन्दी शीर्षक

A heading in Devanagari.

[^first]: This is the first note.
[^second]: This is the second note, with `code` in it.
