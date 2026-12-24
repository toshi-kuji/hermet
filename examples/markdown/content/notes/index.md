+++
title = "Notes"
description = "A folder of Markdown with the standard page: no template and no Rust of the site's own"
+++

# Notes

This folder holds Markdown files and nothing else. The manifest gives it to `App::markdown` with
`hermet::markdown::page`, and Hermet puts each file in its standard layout, with its standard CSS.

The navigation follows the subfolders. `topics/` has no `index.md`, so its entry is the folder's name, without a
link, and its pages are under it: [layers](topics/layers.md) and [the order of the pages](topics/order.md).

| Step | The site adds |
| :-- | :-- |
| Start | `.md` files |
| How the pages look | `style.css` |
| The HTML around the content | `layout.html` |
| What a page is made of | a page function of its own |

![Sample diagram](/images/plain.svg)

