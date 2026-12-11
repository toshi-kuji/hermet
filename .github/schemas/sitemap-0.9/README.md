# The schema of the sitemap protocol (0.9)

`sitemap.xsd` is the XML Schema of the sitemap protocol, as sitemaps.org publishes it. CI checks the `sitemap.xml` that
static generation writes against this file (the step "sitemap.xml against the sitemap schema" in
`.github/workflows/ci.yml`), so the check does not depend on a download.

- Source: <https://www.sitemaps.org/schemas/sitemap/0.9/sitemap.xsd>
- Fetched: 2026-12-11. The file says "Last Modifed 2008-03-26"
- SHA-256: `fbec77e84467050d5667394a57cc5cdfe1239d80aca1d61e9e0827173c3d9df9`
- Unchanged, byte for byte: the file has CRLF line endings, and `.gitattributes` keeps Git from converting them, so
  the SHA-256 above can be compared with the source
- Authors: the sponsors of sitemaps.org (Google, Inc., Yahoo, Inc., and Microsoft Corporation)
- License: Creative Commons Attribution-ShareAlike 2.5 (<https://creativecommons.org/licenses/by-sa/2.5/>). The terms
  of sitemaps.org (<https://www.sitemaps.org/terms.html>) license the sitemaps protocol specification, as published on
  the website, under it. The file itself carries no license text

This file is not under Hermet's MIT license, and it is not part of any published crate: it is used only by the test
`a_sitemap_with_dates_is_valid_against_the_sitemap_schema` in `crates/hermet-syntax`, which reads it from the path in
`HERMET_SITEMAP_XSD`.

To replace it with a newer copy, download the source, put the new date and SHA-256 here, and run the test:

```
HERMET_SITEMAP_XSD="$PWD/.github/schemas/sitemap-0.9/sitemap.xsd" cargo test --locked -p hermet-syntax --lib -- --exact tests::a_sitemap_with_dates_is_valid_against_the_sitemap_schema
```
