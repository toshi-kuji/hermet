# Third-party notices

Hermet follows or uses the following software. Each entry says what is used and where. (The crates Hermet depends on
are not listed here: Cargo fetches them, with their own licenses, and none of their source is in this repository.)

## workers-sdk (Wrangler and Miniflare)

- [github.com/cloudflare/workers-sdk](https://github.com/cloudflare/workers-sdk)
- License: MIT OR Apache-2.0 (used here under the MIT license below)
- Used: `hermet dev` runs a site on workerd without Wrangler, with stand-ins of its own for what Wrangler's local mode
  provides: public files (`crates/hermet-cli/src/dev/front.js`), D1 (`d1.js`), KV (`kv.js`) and R2 (`r2.js`). They were
  written to answer as Wrangler 4.172.1 does: the rules for `_redirects`, `_headers` and the file for a URL follow its
  asset worker, the limits and the words of the refusals of KV and R2 follow Miniflare's, and the answers Wrangler gave
  are recorded for comparison (`crates/hermet-cli/tests/front`, `r2`, `d1`, `kv`). `hermet deploy` names and types
  public files as Wrangler does (`crates/hermet-cli/src/assets.rs`), and the splitting of `_headers` rules past the
  limits follows Wrangler's (`crates/hermet-syntax/src/prerender.rs`).

```
Copyright (c) 2020 Cloudflare, Inc. <wrangler@cloudflare.com>

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## mime

- [github.com/broofa/mime](https://github.com/broofa/mime)
- License: MIT
- Used: the table of file extensions and their types (`crates/hermet-cli/src/mime_table.rs`), generated from the table
  of mime 4.0.7 as bundled in Wrangler 4.172.1, so that a public file gets the same type as with Wrangler.

```
MIT License

Copyright (c) 2023 Robert Kieffer

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## workerd

- [github.com/cloudflare/workerd](https://github.com/cloudflare/workerd)
- License: Apache-2.0
- Not in this repository and not redistributed: `hermet dev` downloads the pinned workerd package from the npm
  registry to the user's cache folder and checks its SHA-256 (`crates/hermet-cli/src/workerd.rs`).

## Geist

- [github.com/vercel/geist-font](https://github.com/vercel/geist-font)
- License: SIL Open Font License 1.1 (`website/licenses/Geist-OFL.txt`)
- Used: the website serves the font. `website/static/fonts/geist-latin-wght-normal.woff2` is the latin subset of the
  variable font, taken from the `@fontsource-variable/geist` 5.3.0 package, unchanged.

## IBM Plex Mono

- [github.com/IBM/plex](https://github.com/IBM/plex)
- License: SIL Open Font License 1.1 (`website/licenses/IBM-Plex-Mono-OFL.txt`)
- Used: the website serves the font. `website/static/fonts/ibm-plex-mono-latin-400-normal.woff2` and
  `ibm-plex-mono-latin-500-normal.woff2` are the latin subsets of two weights, taken from the
  `@fontsource/ibm-plex-mono` 5.3.0 package, unchanged.
- Also used: the test site `examples/offline` serves the 400 weight
  (`examples/offline/static/fonts/ibm-plex-mono-latin-400-normal.woff2`, the same file; license in
  `examples/offline/licenses/IBM-Plex-Mono-OFL.txt`), and so does the practice site of the Beginner's Book in
  `docs/beginners-book/practice/manual` (the same file under `static/fonts/`; license in `licenses/`).

## uPlot

- [github.com/leeoniya/uPlot](https://github.com/leeoniya/uPlot)
- License: MIT (`examples/client-loading/licenses/uplot.txt`)
- Used: the test site `examples/client-loading` draws a chart with it. `examples/client-loading/src/modules/uplot.js`
  is the library's ES module build, v1.6.32.

## Sitemap protocol schema

- [sitemaps.org/schemas/sitemap/0.9/sitemap.xsd](https://www.sitemaps.org/schemas/sitemap/0.9/sitemap.xsd), by the
  sponsors of sitemaps.org (Google, Inc., Yahoo, Inc., and Microsoft Corporation)
- License: Creative Commons Attribution-ShareAlike 2.5
  ([creativecommons.org/licenses/by-sa/2.5](https://creativecommons.org/licenses/by-sa/2.5/)), as the
  [terms of sitemaps.org](https://www.sitemaps.org/terms.html) say for the sitemaps protocol specification
- Used: `.github/schemas/sitemap-0.9/sitemap.xsd` is the schema, unchanged. CI checks the `sitemap.xml` of static
  generation against it. It is not in any published crate and not in a built site; the note beside it has the date it
  was fetched and its SHA-256.

## Unicode CLDR

- [cldr.unicode.org](https://cldr.unicode.org/), by Unicode, Inc.; the data from the npm package `cldr-core` 49.0.0
- License: Unicode License v3 (`crates/hermet-macros/LICENSE-UNICODE`)
- Used: `#[derive(hermet::Locale)]` decides the direction of a language's text (left to right or right to left) from
  CLDR 49's scripts written right to left (`scriptMetadata`) and the likely script of each language and of each
  language in a region (`likelySubtags`). `crates/hermet-macros/src/cldr_direction.rs` holds that part, generated by
  `scripts/cldr-direction.cjs`, which checks the package's SHA-512 and writes the same file each time; the file says
  how to make it again. It is compiled into the derive macro only: a site's Wasm holds the direction of each of its
  languages, not the data.
