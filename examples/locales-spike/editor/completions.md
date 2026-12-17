# What rust-analyzer offers

The answers of `editor/completions.py` (rust-analyzer 1.100.1), from a start on which rust-analyzer had read the
standard library. Keywords, snippets and the methods of traits every type has are left out.

In this container most starts of rust-analyzer do not read the standard library (its own `cargo metadata` call for
the library fails), and on such a start it offers every method without reading the bounds. The script says which
start it was. The list below is from the first full run, made before the manifest's methods were arranged as they are
now; the two places that changed since are marked.

## ctx. in a load that takes context::BundledPage<Lang>

- `locale` (method) fn(&self) -> L
- `page_path` (method) fn(&self) -> PagePath<L>
- `params` (method) fn(&self) -> &RouteParams
- `url` (method) fn(&self) -> Url
- `url_in` (method) fn(&self, L) -> Url

## ctx. in a load that takes context::Page<Lang>

- `locale` (method) fn(&self) -> L
- `page_path` (method) fn(&self) -> PagePath<L>
- `params` (method) fn(&self) -> &RouteParams
- `shared` (method) fn(&self) -> &Shared
- `url` (method) fn(&self) -> Url
- `url_in` (method) fn(&self, L) -> Url

## ctx. in a load that takes context::MemberPage<Lang>

- `locale` (method) fn(&self) -> L
- `page_path` (method) fn(&self) -> PagePath<L>
- `params` (method) fn(&self) -> &RouteParams
- `shared` (method) fn(&self) -> &Shared
- `member` (method) fn(&self) -> &Member
- `url` (method) fn(&self) -> Url
- `url_in` (method) fn(&self, L) -> Url

## _ctx. in a load that takes context::BundledPage (no language)

- `params` (method) fn(&self) -> &RouteParams

## ctx.lo (typing the start of locale) on context::BundledPage (no language)

- `params` (method) fn(&self) -> &RouteParams

## ctx. in a Server Island that takes context::ServerIsland<Lang>

Asked again after the change (one place, on a start that had read the standard library):

- `locale` (method) fn(&self) -> L
- `deps` (method) fn(&self) -> &GetDeps
- `session` (method) fn(&self) -> Option<&Session>
- `params` (method) fn(&self) -> &RouteParams

## ctx. in a Server Island that takes context::ServerIsland<context::WithQuery<Lang>>

From the first run, where `locale` was written `fn(&self) -> impl Locale`; it is `fn(&self) -> L` now, as above.

- `locale` (method)
- `deps` (method) fn(&self) -> &GetDeps
- `session` (method) fn(&self) -> Option<&Session>
- `params` (method) fn(&self) -> &RouteParams
- `query` (method) fn(&self) -> &Query

## Lang::

- `En` (variant) En
- `Ja` (variant) Ja
- `PtBr` (variant) PtBr
- `Ar` (variant) Ar
- `from_tag` (function) fn(&str) -> Option<Lang>
- `hello` (method) fn(self) -> &'static str
- `ALL = &[En, Ja, PtBr, Ar]` (const) pub const ALL: &'static [Lang]
- `DEFAULT = En` (const) pub const DEFAULT: Lang
- `tag` (method) fn(self) -> &'static str
- `prefix` (method) fn(self) -> Option<&'static str>
- `dir` (method) fn(self) -> Dir
- `path` (function) fn(&str) -> Result<PagePath<Lang>, PagePathRefused>
- `url` (method) fn(self, &PagePath<Lang>) -> Url
- `urls` (function) fn(&PagePath<Lang>) -> Vec<(Lang, Url), Global>
- `purges` (function) fn(&PagePath<Lang>) -> Vec<Purge, Global>

## lang. (a value of Lang)

- `hello` (method) fn(self) -> &'static str
- `tag` (method) fn(self) -> &'static str
- `prefix` (method) fn(self) -> Option<&'static str>
- `dir` (method) fn(self) -> Dir
- `url` (method) fn(self, &PagePath<Lang>) -> Url

## context::

From the first run. `IslandKind` was offered too; it is hidden from the documentation since, and that it is no longer
offered was not asked again.

- `BundledMemberPage` (struct) BundledMemberPage<L>
- `BundledPage` (struct) BundledPage<L>
- `MemberPage` (struct) MemberPage<L>
- `Page` (struct) Page<L>
- `ServerIsland` (struct) ServerIsland<K>
- `WithQuery` (struct) WithQuery<L>

## Not asked on a start that had read the standard library

- `App::new(…).locales::<Lang>().` and `Page::at("/", pages::home::load).` in the manifest.
