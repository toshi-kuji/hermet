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

## ctx. in a Server Island that takes context::ServerIsland<Lang>

- `locale` (method) fn(&self) -> impl Locale
- `deps` (method) fn(&self) -> &GetDeps
- `session` (method) fn(&self) -> Option<&Session>
- `params` (method) fn(&self) -> &RouteParams

## ctx. in a Server Island that takes context::ServerIsland<context::WithQuery<Lang>>

- `locale` (method) fn(&self) -> impl Locale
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

- `BundledMemberPage` (struct) BundledMemberPage<L>
- `BundledPage` (struct) BundledPage<L>
- `IslandKind` (trait) 
- `MemberPage` (struct) MemberPage<L>
- `Page` (struct) Page<L>
- `ServerIsland` (struct) ServerIsland<K>
- `WithQuery` (struct) WithQuery<L>

## ctx.lo (typing the start of locale) on context::BundledPage (no language)

- `params` (method) fn(&self) -> &RouteParams

