# Footnotes in a converted page

This page is written for the sample. It is not part of the workers-rs guide. It shows that a Markdown page with footnotes goes through the allowlist of trusted HTML.

A footnote is a number in the text[^first]. Select it to go to the note at the end of the page, and select the arrow after the note to come back. A page can have more than one[^second].

## What the render program changes

fhl writes each footnote with an `id`, a link to the note, a link back, and a `role` that tells a screen reader which is which. The render program adds the `c-` prefix to the ids and to the links, and writes two numeric character references as the characters themselves. Hermet then checks the result.

[^first]: This is the first note.
[^second]: This is the second note, with `code` in it.
