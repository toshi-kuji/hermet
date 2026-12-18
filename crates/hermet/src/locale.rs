//! The languages of a site, as a type (Issue #302): `#[derive(hermet::Locale)]` on an enum, and the URLs made from it.
//!
//! ```
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! pub enum Lang {
//!     #[locale(default)]
//!     En,                        // the tag "en", from the name
//!     Ja,
//!     #[locale(tag = "pt-BR")]   // a tag of more than one part is written
//!     PtBr,
//!     Ar,                        // right to left, from Unicode CLDR
//!     #[locale(tag = "ku", dir = "rtl")]
//!     Kurdish,                   // the site says the direction
//! }
//!
//! use hermet::Dir;
//! assert_eq!(Lang::PtBr.tag(), "pt-BR");
//! assert_eq!(Lang::PtBr.prefix().map(|p| p.as_str()), Some("pt-br"));
//! assert_eq!(Lang::En.prefix(), None);
//! assert_eq!((Lang::Ja.dir(), Lang::Ar.dir(), Lang::Kurdish.dir()), (Dir::Ltr, Dir::Rtl, Dir::Rtl));
//! assert_eq!(Lang::DEFAULT, Lang::En);
//! assert_eq!(Lang::ALL.len(), 5);
//! assert_eq!(Lang::from_tag("PT-br"), Some(Lang::PtBr));
//!
//! let article = Lang::path("/articles/1")?;
//! assert_eq!(Lang::Ja.url(&article).as_str(), "/ja/articles/1");
//! assert_eq!(Lang::En.url(&article).as_str(), "/articles/1");
//! assert_eq!(Lang::urls(&article).len(), 5);
//! assert!(Lang::path("/ja/articles/1").is_err());
//! # Ok::<(), hermet::PagePathRefused>(())
//! ```
//!
//! What the derive decides, when the site is compiled:
//! - the tag: written (`tag = "pt-BR"`), or the variant's name when it is a language of two or three letters (`En` is
//!   `en`). It must have the form of BCP 47, and is written in its canonical case (`pt-br` is `pt-BR`). Two languages
//!   with one tag do not compile;
//! - the prefix: the tag in lowercase (`pt-br`). The default language has none, unless the enum says
//!   `#[locale(prefix = "all")]`;
//! - the direction: what the site writes (`dir = "ltr"` or `"rtl"`), else from Unicode CLDR: the script subtag of the
//!   tag (`az-Arab` right to left, `ar-Latn` left to right), then the likely script of the language with its region
//!   (`pa-PK` right to left, `pa-IN` left to right), then of the language (`ar`, `he`, `fa`). A language CLDR does not
//!   list is left to right. The data is CLDR 49's, kept in Hermet (`crates/hermet-macros/src/cldr_direction.rs`).
//!
//! The impl holds only the result, as `match` arms: a site's Wasm has no table of languages and no code to decide them.
//! A site that declares no language has none of this.
//!
//! A path of one language type is not accepted by another:
//!
//! ```compile_fail,E0308
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, Ja }
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Other { #[locale(default)] En, Fr }
//! fn url() -> Result<hermet::Url, hermet::PagePathRefused> { Ok(Lang::Ja.url(&Other::path("/a")?)) }
//! ```
//!
//! What the derive refuses, each a compile error at the place to change:
//!
//! ```compile_fail
//! // No default language
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { En, Ja }
//! ```
//!
//! ```compile_fail
//! // Two default languages
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, #[locale(default)] Ja }
//! ```
//!
//! ```compile_fail
//! // Two languages with one tag: they would answer one URL
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, #[locale(tag = "EN")] English }
//! ```
//!
//! ```compile_fail
//! // A tag of a wrong form (BCP 47 separates with -)
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, #[locale(tag = "pt_BR")] PtBr }
//! ```
//!
//! ```compile_fail
//! // A name that is not a tag of two or three letters, without the tag written
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, PtBr }
//! ```
//!
//! ```compile_fail
//! // A direction other than "ltr" and "rtl"
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, #[locale(tag = "ku", dir = "right")] Ku }
//! ```
//!
//! ```compile_fail
//! // A language holds no value
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
//! enum Lang { #[locale(default)] En, Ja(u8) }
//! ```

use crate::Url;
use std::marker::PhantomData;

/// The direction of a language's text, for `dir` on `<html>`: [`Locale::dir`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    /// Left to right (`ltr`)
    Ltr,
    /// Right to left (`rtl`): Arabic, Hebrew, Persian, Urdu and the other languages written so
    Rtl,
}

impl Dir {
    /// The value of the `dir` attribute: `"ltr"` or `"rtl"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Dir::Ltr => "ltr",
            Dir::Rtl => "rtl",
        }
    }
}

/// The languages of a site. Implemented by `#[derive(hermet::Locale)]`, which checks each language when the site is
/// compiled (see [the module](crate::locale)); the derive also writes the same functions on the enum itself, so
/// `Lang::Ja.tag()` needs no `use`.
pub trait Locale: Copy + Eq + 'static {
    /// Every language of the site, in the order of the enum. The languages of the site, not of one page: a page may not
    /// exist in each of them.
    const ALL: &'static [Self];
    /// The default language (`#[locale(default)]`).
    const DEFAULT: Self;

    /// The language tag, in its canonical case (`pt-BR`): `<html lang>`, `hreflang`.
    fn tag(self) -> &'static str;

    /// The first segment of this language's URLs, the tag in lowercase (`pt-br`), or `None` for the default language when
    /// it has no prefix. A [`Prefix`] is checked when it is made, so a URL made from it stays on the site.
    fn prefix(self) -> Option<Prefix>;

    /// The direction of the language's text, for `dir` on `<html>`.
    fn dir(self) -> Dir;

    /// The language of a tag from outside (a row, a queue's message), in any case (`pt-br` is `pt-BR`). `None` for a tag
    /// that is no language of the site.
    fn from_tag(tag: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|l| l.tag().eq_ignore_ascii_case(tag))
    }

    /// A page's path without a language (`/articles/1`), checked: it starts with one `/`, has no query string and no
    /// fragment, has no segment `.` or `..`, and does not already start with a language's prefix (`/ja/articles/1` is
    /// refused, so that `Lang::Ja.url` never gives `/ja/ja/articles/1`).
    ///
    /// The last two are checked on the path as a browser and the Gate read it, with the `%xx` of letters, digits and
    /// `-._~` decoded ([`normalize_path`](crate::normalize_path)): `/%2e%2E/about` is `/../about`, which a browser would
    /// resolve to `/about` and so lose the language, and `/%6Aa/about` is `/ja/about`. The path is kept as it was written.
    fn path(path: &str) -> Result<PagePath<Self>, PagePathRefused> {
        let refused = |reason| Err(PagePathRefused { path: path.to_string(), reason });
        if !path.starts_with('/') || path.starts_with("//") {
            return refused(Refusal::NotAPath);
        }
        if path.contains('\\') || path.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return refused(Refusal::Character);
        }
        if path.contains('?') || path.contains('#') {
            return refused(Refusal::QueryOrFragment);
        }
        let read = crate::normalize_path(path);
        if read.split('/').any(|segment| segment == "." || segment == "..") {
            return refused(Refusal::DotSegment);
        }
        let first = read[1..].split('/').next().unwrap_or("");
        if let Some(l) = Self::ALL.iter().find(|l| l.prefix().is_some_and(|p| p.0.eq_ignore_ascii_case(first))) {
            return refused(Refusal::HasPrefix(l.tag()));
        }
        Ok(PagePath { path: path.to_string(), _locale: PhantomData })
    }

    /// The URL of the page in this language: the path with the language's prefix (`/ja/articles/1`), or the path itself
    /// for a language without a prefix. Any other path keeps its spelling, a `/` at the end included (`/docs/setup/` is
    /// `/ja/docs/setup/`): a public file or a generated page may be served there, before the Gate. The top page is `/ja`,
    /// with no `/` at the end: for a page the Gate serves, that is the form it answers without a redirect
    /// ([`page_path`](crate::page_path)).
    fn url(self, path: &PagePath<Self>) -> Url {
        let url = match self.prefix() {
            None => path.path.clone(),
            Some(prefix) if path.path == "/" => format!("/{}", prefix.0),
            Some(prefix) => format!("/{}{}", prefix.0, path.path),
        };
        // The path starts with one / and has no \ and no control character (Locale::path), and a prefix is one segment
        // of a-z, 0-9 and - (Prefix::new): the check of a same-site path always passes
        Url::local(&url).expect("a language's URL is a path of the site")
    }

    /// The URL of the page in every language of the site, in the order of [`Locale::ALL`], whether the page exists in
    /// each or not: right for a purge, and not the list to write links from.
    fn urls(path: &PagePath<Self>) -> Vec<Url> {
        Self::ALL.iter().map(|l| l.url(path)).collect()
    }
}

/// The first segment of a language's URLs (`ja`, `pt-br`): one or more of `a`–`z`, `0`–`9` and `-`. The derive makes
/// it from the tag. A hand-written [`Locale`] makes it in a `const`, so that a wrong prefix stops the compilation:
///
/// ```
/// const JA: hermet::Prefix = hermet::Prefix::new("ja");
/// assert_eq!(JA.as_str(), "ja");
/// ```
///
/// ```compile_fail,E0080
/// // Empty: the URL of /docs would be //docs, another host
/// const DEFAULT: hermet::Prefix = hermet::Prefix::new("");
/// ```
///
/// ```compile_fail,E0080
/// // More than one segment, or a character of another kind
/// const JA: hermet::Prefix = hermet::Prefix::new("ja/jp");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Prefix(&'static str);

impl Prefix {
    /// A prefix, checked. Panics when it is empty or holds anything but `a`–`z`, `0`–`9` and `-`: in a `const`, that is a
    /// compile error.
    pub const fn new(prefix: &'static str) -> Prefix {
        let bytes = prefix.as_bytes();
        if bytes.is_empty() {
            panic!("a language's prefix is not empty: a language without one returns None");
        }
        let mut i = 0;
        while i < bytes.len() {
            if !matches!(bytes[i], b'a'..=b'z' | b'0'..=b'9' | b'-') {
                panic!("a language's prefix is one segment of a-z, 0-9 and - (pt-br)");
            }
            i += 1;
        }
        Prefix(prefix)
    }

    /// The prefix (`pt-br`).
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// A page's path without a language, for the languages `L` (`Lang::path("/articles/1")?`). Only `L` makes its URLs:
/// a path of another language type does not compile there.
pub struct PagePath<L> {
    path: String,
    _locale: PhantomData<fn() -> L>,
}

impl<L> PagePath<L> {
    /// The path as it was given (`/articles/1`).
    pub fn as_str(&self) -> &str {
        &self.path
    }
}

impl<L> Clone for PagePath<L> {
    fn clone(&self) -> Self {
        PagePath { path: self.path.clone(), _locale: PhantomData }
    }
}

impl<L> PartialEq for PagePath<L> {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl<L> Eq for PagePath<L> {}

impl<L> std::fmt::Debug for PagePath<L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PagePath").field(&self.path).finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Refusal {
    NotAPath,
    Character,
    QueryOrFragment,
    DotSegment,
    HasPrefix(&'static str),
}

/// A path that [`Locale::path`] refused. Converts to the error of a `load`, an Island or a handler (`hermet::Result`)
/// and to [`Reject`](crate::Reject) with `?`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePathRefused {
    path: String,
    reason: Refusal,
}

impl std::fmt::Display for PagePathRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = &self.path;
        match &self.reason {
            Refusal::NotAPath => write!(f, "{path:?} is not a path of this site: a page's path starts with one / (/articles/1)"),
            Refusal::Character => write!(f, "{path:?} has a space, a control character or a \\: a page's path has none"),
            Refusal::QueryOrFragment => write!(f, "{path:?} has a query string or a fragment: a page's path names the page alone (/articles/1)"),
            Refusal::DotSegment => write!(f, "{path:?} has a segment . or .. (%2e counts as .): a browser would resolve it and drop the language's prefix"),
            Refusal::HasPrefix(tag) => write!(f, "{path:?} already starts with the prefix of the language {tag}: give the path without a language (/articles/1), and the language makes its URL"),
        }
    }
}

impl std::error::Error for PagePathRefused {}

/// The language type of a site that declares none: what the context types take when no language is written
/// (`context::Page` is `context::Page<NoLocale>`). A site does not write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoLocale {
    _no_value: (),
}

/// The language type of a page marked `.unlocalized()`: one page, at its path only, on a site with languages. A site
/// does not write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unlocalized {
    _no_value: (),
}

/// What the context of a page holds of its language: nothing on a site without languages ([`NoLocale`]), and the
/// language with the page's URL on a site with them. Hermet implements it for `NoLocale` and for every [`Locale`].
#[doc(hidden)]
pub trait SiteLocale: 'static {
    type Here: 'static;
    /// Whether this is a language type of a site ([`Locale`]) and not [`NoLocale`]
    const LOCALIZED: bool;
    fn here() -> Self::Here;
    /// What a site with languages adds to the Gate and the Renderer; `None` without languages
    fn hooks() -> Option<&'static LocaleHooks>;
}

impl SiteLocale for NoLocale {
    type Here = ();
    const LOCALIZED: bool = false;
    fn here() {}
    fn hooks() -> Option<&'static LocaleHooks> {
        None
    }
}

/// The language types of pages a site with the language type `Site` takes (`App::page`): a page that reads no language
/// ([`NoLocale`]), one in the site's languages (`Site`), and, on a site with languages, one marked `.unlocalized()`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a page of language type `{Self}` cannot be added to an `App<{Site}>`",
    label = "the page's language type is not the site's",
    note = "a page whose `load` takes `context::Page<Lang>` (or another context with a language) is added to the `App<Lang>` that `.locales()` made, with the same `Lang`",
    note = "a site without languages (`App`) takes pages whose `load` reads no language, and no page marked `.unlocalized()`"
)]
pub trait PageOf<Site> {}
impl<S: SiteLocale> PageOf<S> for NoLocale {}
impl<L: Locale> PageOf<L> for L {}
impl<L: Locale> PageOf<L> for Unlocalized {}

/// The pages that can be given `.only_in(…)` with languages of type `L`: one that reads no language, and one in the
/// languages of `L` already.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`.only_in(…)` with languages of type `{L}` is not for a page of language type `{Self}`",
    label = "this page cannot be given its languages",
    note = "a page marked `.unlocalized()` is at its path only, in no language: it does not take `.only_in(…)` as well. Keep one of the two",
    note = "a page whose `load` reads a language takes `.only_in(…)` with languages of that type"
)]
pub trait OnlyIn<L> {}
impl<L: Locale> OnlyIn<L> for NoLocale {}
impl<L: Locale> OnlyIn<L> for L {}

/// The language of the page being rendered and its URL, in the context of a page of a site with languages.
#[doc(hidden)]
pub struct Here<L> {
    pub(crate) locale: L,
    pub(crate) url: Url,
}

impl<L: Locale> SiteLocale for L {
    type Here = Here<L>;
    const LOCALIZED: bool = true;
    fn hooks() -> Option<&'static LocaleHooks> {
        Some(HooksOf::<L>::HOOKS)
    }
    fn here() -> Here<L> {
        PAGE.with(|page| match &*page.borrow() {
            Some((locale, path)) => Here { locale: L::ALL[usize::from(locale.index)], url: Url::local(path).unwrap_or_else(|| default_url::<L>()) },
            None => Here { locale: L::DEFAULT, url: default_url::<L>() },
        })
    }
}

fn default_url<L: Locale>() -> Url {
    L::DEFAULT.url(&PagePath { path: "/".to_string(), _locale: PhantomData })
}

/// The languages a page is at: every language of the site, the ones of `.only_in(…)` (a bit per language, in the order
/// of [`Locale::ALL`]), or none, for a page marked `.unlocalized()`, which is at its path only.
///
/// Two halves of 32 bits, so that a `Page` keeps the alignment it had without languages (a `u64` would make it 8 on
/// wasm32, and every move of a page larger, in the Worker of every site).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageLangs([u32; 2]);

impl PageLangs {
    pub(crate) const EVERY: PageLangs = PageLangs([u32::MAX; 2]);
    /// No language: `.only_in(…)` cannot give it (an empty list does not compile)
    pub(crate) const UNLOCALIZED: PageLangs = PageLangs([0; 2]);

    pub(crate) fn only(mask: u64) -> PageLangs {
        PageLangs([mask as u32, (mask >> 32) as u32])
    }

    pub(crate) fn has(self, index: usize) -> bool {
        index < 64 && self.0[index / 32] & (1 << (index % 32)) != 0
    }
}

/// The language a page is rendered in, as the Renderer and the templates need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageLocale {
    pub(crate) index: u8,
    pub(crate) tag: &'static str,
    pub(crate) dir: &'static str,
}

std::thread_local! {
    /// The language and the path of the page whose `load` is being called. Set by the Renderer just before it calls the
    /// `load` and put back just after (no `await` between the two): the call reads it before it returns its future.
    static PAGE: std::cell::RefCell<Option<(PageLocale, std::rc::Rc<str>)>> = const { std::cell::RefCell::new(None) };
    /// The language of the page whose template is being written: `{hermet:lang}` and `{hermet:dir}` read it. Set around
    /// the writing alone, which does not wait for anything.
    static RENDERING: std::cell::Cell<Option<PageLocale>> = const { std::cell::Cell::new(None) };
}

/// Whether no template is being written in a language: what is left between two requests.
#[cfg(test)]
pub(crate) fn rendering_is_empty() -> bool {
    RENDERING.with(|rendering| rendering.get().is_none())
}

/// Runs `f` with `locale` and `path` as the page whose `load` is called, and puts back what was there, also when `f`
/// panics.
pub(crate) fn with_page(locale: PageLocale, path: &str, f: &mut dyn FnMut()) {
    struct Restore(Option<(PageLocale, std::rc::Rc<str>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            PAGE.with(|page| *page.borrow_mut() = before);
        }
    }
    let _restore = Restore(PAGE.with(|page| page.borrow_mut().replace((locale, std::rc::Rc::from(path)))));
    f();
}

/// The language of the page whose `load` is being called, taken when the call is made: what its template is written
/// with later.
pub(crate) fn page_locale() -> Option<PageLocale> {
    PAGE.with(|page| page.borrow().as_ref().map(|(locale, _)| *locale))
}

/// Writes a template with `locale` as the language of `{hermet:lang}` and `{hermet:dir}`, and puts back the language
/// that was there, also when the writing panics: a template written inside another is written in its own language,
/// and the outer one goes on in the outer language.
pub(crate) fn render_in<R>(locale: Option<PageLocale>, f: impl FnOnce() -> R) -> R {
    let Some(locale) = locale else { return f() };
    struct Restore(Option<PageLocale>);
    impl Drop for Restore {
        fn drop(&mut self) {
            RENDERING.with(|rendering| rendering.set(self.0));
        }
    }
    let _restore = Restore(RENDERING.with(|rendering| rendering.replace(Some(locale))));
    f()
}

std::thread_local! {
    /// The default language of the site with languages whose work is running ([`in_site`], [`InSite`]): what
    /// `{hermet:lang}` writes in a document that is not rendered as a page in a language (a page a form's handler
    /// renders, the pages of a folder of Markdown). Set only while that work runs, so another site on the same thread
    /// (a test, a process with two manifests) never takes it
    static SITE_DEFAULT: std::cell::Cell<Option<PageLocale>> = const { std::cell::Cell::new(None) };
}

/// Puts back the site's default language that was there before, also when what ran panics.
struct RestoreSite(Option<PageLocale>);

impl Drop for RestoreSite {
    fn drop(&mut self) {
        SITE_DEFAULT.with(|default| default.set(self.0));
    }
}

/// Runs `f` with `default` as the site's default language, and puts back what was there (the render program, for the
/// pages it writes).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn in_site<R>(default: PageLocale, f: impl FnOnce() -> R) -> R {
    let _restore = RestoreSite(SITE_DEFAULT.with(|site| site.replace(Some(default))));
    f()
}

/// A future of a site with languages (a handler's work in the Gate), run with the site's default language: set on each
/// poll and put back when the poll returns, so the requests of the site that are awaited in between, and any other
/// site, see what was there.
pub(crate) struct InSite<'a, T> {
    pub(crate) default: PageLocale,
    pub(crate) work: std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
}

impl<T> std::future::Future for InSite<'_, T> {
    type Output = T;
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<T> {
        let _restore = RestoreSite(SITE_DEFAULT.with(|site| site.replace(Some(self.default))));
        self.work.as_mut().poll(cx)
    }
}

#[cfg(test)]
pub(crate) fn site_default_is_empty() -> bool {
    SITE_DEFAULT.with(|site| site.get().is_none())
}

/// What a handler of the Gate returns (`crate::runtime::in_site`)
pub(crate) type InSiteWork = std::pin::Pin<Box<dyn std::future::Future<Output = std::result::Result<worker::Response, crate::Reject>>>>;

/// The language `{hermet:lang}` and `{hermet:dir}` write: the page's, else the default of the site whose work is
/// running. A site that declares no languages has neither, and its template stops there with the reason. (A page of
/// such a site that writes them stops it before, when the manifest is complete: [`crate::runtime::__erase_app`].)
fn written() -> PageLocale {
    RENDERING.with(|rendering| rendering.get()).or_else(|| SITE_DEFAULT.with(|default| default.get())).unwrap_or_else(|| {
        panic!("a template writes {{hermet:lang}} or {{hermet:dir}}, and the site declares no languages (App::locales): write the language as text (<html lang=\"en\">), or declare the site's languages")
    })
}

/// The value of `{hermet:lang}`: the tag of the language of the page being written. Called by templates.
#[doc(hidden)]
pub fn __page_lang() -> &'static str {
    written().tag
}

/// The value of `{hermet:dir}`: the direction of the language of the page being written. Called by templates.
#[doc(hidden)]
pub fn __page_dir() -> &'static str {
    written().dir
}

/// What the Gate and the Renderer find at a path without its language: a page and its languages, something that is not
/// a page (a file, public text), or nothing.
pub(crate) enum Found {
    Page(PageLangs),
    Other,
    Nothing,
}

/// Where a request goes on a site with languages.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Routed<'a> {
    /// The path to look up, without the language's prefix, and the language of the page (none for what is not a page)
    Path(&'a str, Option<PageLocale>),
    NotFound,
    /// The page in one of its languages: a path without a language on a site with a prefix on every language
    Redirect(String),
}

/// What a site with languages adds to the Gate and the Renderer. `App::locales` puts it in the manifest; a manifest
/// without languages has none, and none of this code is in its Worker.
#[doc(hidden)]
pub struct LocaleHooks {
    /// Where a request for this path goes, with the visitor's `Accept-Language` (the Gate) or none (the Renderer)
    pub(crate) route: for<'a> fn(&crate::App, &'a str, Option<&str>) -> Routed<'a>,
    /// The Gate's answer for a path the routing per language does not serve: a 404, or a redirect
    /// (`crate::runtime::gate_language`)
    pub(crate) gate: fn(&crate::App, &worker::Request, &worker::Url, &str) -> Option<worker::Result<worker::Response>>,
    /// The key of a page kept across deploys, with what the declaration decides (`fingerprint`)
    pub(crate) kept_html_key: fn(&str) -> String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) with_page: fn(PageLocale, &str, &mut dyn FnMut()),
    /// The site's default language (the render program writes a generated page in it)
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) default_locale: fn() -> PageLocale,
    /// A handler's work (a form, an API), run in the site ([`InSite`])
    pub(crate) in_site: fn(InSiteWork) -> InSiteWork,
    /// The tag of the language whose prefix is this first segment of a path, compared ignoring case
    pub(crate) prefix_of: fn(&str) -> Option<&'static str>,
    /// The prefix of the language at this index of `Locale::ALL`, if it has one
    pub(crate) prefix_at: fn(usize) -> Option<&'static str>,
    pub(crate) count: fn() -> usize,
}

pub(crate) struct HooksOf<L>(PhantomData<L>);

impl<L: Locale> HooksOf<L> {
    pub(crate) const HOOKS: &'static LocaleHooks = &LocaleHooks {
        route: |app, path, accept| route::<L>(path, &|p| crate::runtime::found_at::<L>(app, p), accept),
        gate: |app, req, url, path| crate::runtime::gate_language::<L>(app, HooksOf::<L>::HOOKS, req, url, path),
        kept_html_key: |html_key| format!("{html_key}-{}", fingerprint::<L>()),
        with_page,
        default_locale: || locale_of::<L>(default_index::<L>()),
        in_site: |work| Box::pin(InSite { default: locale_of::<L>(default_index::<L>()), work }),
        prefix_of: prefix_of::<L>,
        prefix_at: |index| L::ALL.get(index).and_then(|l| l.prefix()).map(|p| p.0),
        count: || L::ALL.len(),
    };
}

fn locale_of<L: Locale>(index: usize) -> PageLocale {
    let l = L::ALL[index];
    PageLocale { index: index as u8, tag: l.tag(), dir: l.dir().as_str() }
}

fn default_index<L: Locale>() -> usize {
    L::ALL.iter().position(|l| *l == L::DEFAULT).unwrap_or(0)
}

/// The language of a path and the path without it (see [`Routed`]). A prefix is matched as it is written in URLs, in
/// lowercase: `/JA/about` is no language's path.
fn route<'a, L: Locale>(path: &'a str, found: &dyn Fn(&str) -> Found, accept: Option<&str>) -> Routed<'a> {
    let end = path[1..].find('/').map_or(path.len(), |i| i + 1);
    let first = &path[1..end];
    if let Some(index) = L::ALL.iter().position(|l| l.prefix().is_some_and(|p| p.as_str() == first)) {
        let rest = if end == path.len() { "/" } else { &path[end..] };
        return match found(rest) {
            Found::Page(langs) if langs.has(index) => Routed::Path(rest, Some(locale_of::<L>(index))),
            _ => Routed::NotFound,
        };
    }
    match found(path) {
        // One page at its path: written in the default language ({hermet:lang})
        Found::Page(PageLangs::UNLOCALIZED) => Routed::Path(path, Some(locale_of::<L>(default_index::<L>()))),
        Found::Page(langs) => {
            if L::DEFAULT.prefix().is_some() {
                match choose::<L>(accept, langs) {
                    Some(index) => Routed::Redirect(url_in::<L>(index, path)),
                    None => Routed::NotFound,
                }
            } else {
                let index = default_index::<L>();
                if langs.has(index) {
                    Routed::Path(path, Some(locale_of::<L>(index)))
                } else {
                    Routed::NotFound
                }
            }
        }
        Found::Other | Found::Nothing => Routed::Path(path, None),
    }
}

fn url_in<L: Locale>(index: usize, path: &str) -> String {
    match L::ALL[index].prefix() {
        None => path.to_string(),
        Some(prefix) if path == "/" => format!("/{}", prefix.0),
        Some(prefix) => format!("/{}{path}", prefix.0),
    }
}

/// The language a visitor is sent to, among the page's: the first in `Accept-Language`, by its weight, that is one of
/// them (`ja-JP` matches `ja`, `zh-Hant-TW` matches `zh-Hant` before `zh-Hans`, and `pt` matches `pt-BR`), else the default language when the page is in it, else the
/// page's first language in the order of the enum.
fn choose<L: Locale>(accept: Option<&str>, langs: PageLangs) -> Option<usize> {
    let allowed = |i: &usize| langs.has(*i);
    let mut wanted: Vec<(&str, u16)> = accept
        .unwrap_or("")
        .split(',')
        .filter_map(|item| {
            let mut parts = item.split(';');
            let range = parts.next()?.trim();
            let weight = parts.find_map(|p| p.trim().strip_prefix("q=")).map_or(Some(1000), quality)?;
            (!range.is_empty() && range != "*" && weight > 0).then_some((range, weight))
        })
        .collect();
    // By weight, the order of the header among equals
    wanted.sort_by(|a, b| b.1.cmp(&a.1));
    let primary = |tag: &str| tag.split('-').next().unwrap_or("").to_ascii_lowercase();
    let exactly = |range: &str| (0..L::ALL.len()).filter(allowed).find(|&i| L::ALL[i].tag().eq_ignore_ascii_case(range));
    for (range, _) in &wanted {
        // The range, then the range with its last subtags taken off, one at a time (RFC 4647, lookup): zh-Hant-TW is
        // zh-Hant before it is zh. A subtag of one letter goes with the one after it (x-…, an extension)
        let mut lookup: &str = range;
        let found = loop {
            if let Some(i) = exactly(lookup) {
                break Some(i);
            }
            let Some(at) = lookup.rfind('-') else { break None };
            lookup = &lookup[..at];
            if lookup.rfind('-').is_some_and(|at| lookup.len() - at == 2) {
                lookup = &lookup[..lookup.len() - 2];
            }
        };
        // Else a language of the page with the same primary subtag: zh-HK finds zh-Hant or zh-Hans, the first in the
        // order of the enum
        let found = found.or_else(|| (0..L::ALL.len()).filter(allowed).find(|&i| primary(L::ALL[i].tag()) == primary(range)));
        if found.is_some() {
            return found;
        }
    }
    let default = default_index::<L>();
    if langs.has(default) {
        return Some(default);
    }
    (0..L::ALL.len()).find(|i| allowed(i))
}

/// A weight of `Accept-Language` (`0.8`), in thousandths; `None` for one that is not a weight.
fn quality(text: &str) -> Option<u16> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    if part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let thousandths = format!("{part:0<3}").parse::<u16>().ok()?;
    match whole {
        "0" => Some(thousandths),
        "1" if thousandths == 0 => Some(1000),
        _ => None,
    }
}

fn fingerprint<L: Locale>() -> String {
    // FNV-1a over what the declaration decides: each language's tag, prefix and direction in order, and the default
    let mut text = String::new();
    for l in L::ALL {
        text.push_str(&format!("{}|{}|{};", l.tag(), l.prefix().map_or("", |p| p.0), l.dir().as_str()));
    }
    text.push_str(L::DEFAULT.tag());
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

fn prefix_of<L: Locale>(segment: &str) -> Option<&'static str> {
    L::ALL.iter().find(|l| l.prefix().is_some_and(|p| p.0.eq_ignore_ascii_case(segment))).map(|l| l.tag())
}

#[cfg(test)]
mod tests {
    use super::*;

    // What the derive writes for `enum L { #[locale(default)] En, Ja, #[locale(tag = "pt-BR")] PtBr }`, by hand: the
    // derive itself is tested from outside the crate (tests/locale.rs), where `::hermet` is this crate
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum L {
        En,
        Ja,
        PtBr,
    }
    impl Locale for L {
        const ALL: &'static [Self] = &[L::En, L::Ja, L::PtBr];
        const DEFAULT: Self = L::En;
        fn tag(self) -> &'static str {
            match self {
                L::En => "en",
                L::Ja => "ja",
                L::PtBr => "pt-BR",
            }
        }
        fn prefix(self) -> Option<Prefix> {
            const JA: Prefix = Prefix::new("ja");
            const PT_BR: Prefix = Prefix::new("pt-br");
            match self {
                L::En => None,
                L::Ja => Some(JA),
                L::PtBr => Some(PT_BR),
            }
        }
        fn dir(self) -> Dir {
            Dir::Ltr
        }
    }

    /// The table of Issue #302: what `Lang::path` accepts and refuses
    #[test]
    fn a_path_is_a_page_without_a_language() {
        for ok in ["/articles/1", "/docs/setup/", "/", "/japan/", "/jab", "/%E6%97%A5", "/.well-known/x", "/a..b/", "/.../", "/%2E%2E%2E/", "/%6Aapan/", "/%2Fja/x"] {
            assert_eq!(L::path(ok).map(|p| p.as_str().to_string()), Ok(ok.to_string()), "{ok}");
        }
        for (bad, says) in [
            ("/ja/articles/1", "prefix of the language ja"),
            ("/ja", "prefix of the language ja"),
            ("/JA/x", "prefix of the language ja"),
            ("/pt-br/x", "prefix of the language pt-BR"),
            // As a browser and the Gate read it: %6A is j, %41 is A
            ("/%6Aa/about", "prefix of the language ja"),
            ("/%4A%41", "prefix of the language ja"),
            ("/pt%2Dbr/x", "prefix of the language pt-BR"),
            // A segment . or .., written or with %2e in any case and mix: a browser resolves it, and the prefix goes
            ("/../about", "segment . or .."),
            ("/%2e%2E/about", "segment . or .."),
            ("/.%2e/about", "segment . or .."),
            ("/%2E./about", "segment . or .."),
            ("/a/./b", "segment . or .."),
            ("/a/%2e", "segment . or .."),
            ("/a/..", "segment . or .."),
            ("/.", "segment . or .."),
            ("https://example.com", "starts with one /"),
            ("//example.com", "starts with one /"),
            ("articles/1", "starts with one /"),
            ("", "starts with one /"),
            ("/articles/1?sort=new", "query string or a fragment"),
            ("/a#b", "query string or a fragment"),
            ("/a b", "a space"),
            ("/a\\b", "a space"),
            ("/a\nb", "a space"),
        ] {
            let e = L::path(bad).unwrap_err();
            assert!(e.to_string().contains(says), "{bad:?}: {e}");
        }
    }

    #[test]
    fn a_url_is_the_path_with_the_languages_prefix() {
        let article = L::path("/articles/1").unwrap();
        assert_eq!(L::En.url(&article).as_str(), "/articles/1");
        assert_eq!(L::Ja.url(&article).as_str(), "/ja/articles/1");
        assert_eq!(L::PtBr.url(&article).as_str(), "/pt-br/articles/1");
        let root = L::path("/").unwrap();
        assert_eq!(L::urls(&root).iter().map(Url::as_str).collect::<Vec<_>>(), ["/", "/ja", "/pt-br"]);
        let docs = L::path("/docs/setup/").unwrap();
        assert_eq!(L::Ja.url(&docs).as_str(), "/ja/docs/setup/");
        assert_eq!(L::from_tag("pt-br"), Some(L::PtBr));
        assert_eq!(L::from_tag("PT-BR"), Some(L::PtBr));
        assert_eq!(L::from_tag("fr"), None);
        assert_eq!((Dir::Ltr.as_str(), Dir::Rtl.as_str()), ("ltr", "rtl"));
    }

    /// `L` with a prefix on every language, as `#[locale(prefix = "all")]` writes it
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum All {
        En,
        Ja,
    }
    impl Locale for All {
        const ALL: &'static [Self] = &[All::En, All::Ja];
        const DEFAULT: Self = All::En;
        fn tag(self) -> &'static str {
            match self {
                All::En => "en",
                All::Ja => "ja",
            }
        }
        fn prefix(self) -> Option<Prefix> {
            const EN: Prefix = Prefix::new("en");
            const JA: Prefix = Prefix::new("ja");
            Some(match self {
                All::En => EN,
                All::Ja => JA,
            })
        }
        fn dir(self) -> Dir {
            Dir::Ltr
        }
    }

    /// A site's paths: `/about` in every language, `/campaign` in Japanese only, `/status` unlocalized, `/feed.xml`
    /// public text
    fn site(path: &str) -> Found {
        match path {
            "/" | "/about" => Found::Page(PageLangs::EVERY),
            "/campaign" => Found::Page(PageLangs::only(1 << 1)),
            "/status" => Found::Page(PageLangs::UNLOCALIZED),
            "/feed.xml" => Found::Other,
            _ => Found::Nothing,
        }
    }

    fn at<'a, T: Locale>(path: &'a str, accept: Option<&str>) -> Routed<'a> {
        route::<T>(path, &site, accept)
    }

    fn page<T: Locale>(path: &str, index: usize) -> Routed<'_> {
        Routed::Path(path, Some(locale_of::<T>(index)))
    }

    #[test]
    fn the_default_language_without_a_prefix_is_at_the_path_as_written() {
        assert_eq!(at::<L>("/about", None), page::<L>("/about", 0));
        assert_eq!(at::<L>("/ja/about", None), page::<L>("/about", 1));
        assert_eq!(at::<L>("/pt-br/about", None), page::<L>("/about", 2));
        // The top page of a language is /ja; the Gate has already sent /ja/ there
        assert_eq!(at::<L>("/ja", None), page::<L>("/", 1));
        assert_eq!(at::<L>("/", Some("ja")), page::<L>("/", 0), "no redirect when the default language has no prefix");
        // A prefix is matched as URLs are written: /JA/about is no language's path, and no page's
        assert_eq!(at::<L>("/JA/about", None), Routed::Path("/JA/about", None));
        assert_eq!(at::<L>("/japan/about", None), Routed::Path("/japan/about", None));
        // A page in Japanese only: its English path is a 404, without its load
        assert_eq!(at::<L>("/ja/campaign", None), page::<L>("/campaign", 1));
        assert_eq!(at::<L>("/campaign", Some("ja")), Routed::NotFound);
        assert_eq!(at::<L>("/pt-br/campaign", None), Routed::NotFound);
        // One page at its path, written in the default language
        assert_eq!(at::<L>("/status", None), page::<L>("/status", 0));
        assert_eq!(at::<L>("/ja/status", None), Routed::NotFound);
        // What is not a page is at its path only
        assert_eq!(at::<L>("/feed.xml", None), Routed::Path("/feed.xml", None));
        assert_eq!(at::<L>("/ja/feed.xml", None), Routed::NotFound);
        assert_eq!(at::<L>("/ja/unknown", None), Routed::NotFound);
        assert_eq!(at::<L>("/unknown", None), Routed::Path("/unknown", None));
    }

    #[test]
    fn with_a_prefix_on_every_language_a_path_without_one_redirects() {
        assert_eq!(at::<All>("/en/about", None), page::<All>("/about", 0));
        assert_eq!(at::<All>("/ja/about", None), page::<All>("/about", 1));
        assert_eq!(at::<All>("/about", Some("ja-JP,ja;q=0.9,en;q=0.8")), Routed::Redirect("/ja/about".into()));
        assert_eq!(at::<All>("/about", Some("en-US,en;q=0.9")), Routed::Redirect("/en/about".into()));
        assert_eq!(at::<All>("/about", Some("fr")), Routed::Redirect("/en/about".into()), "a language the site does not have: the default");
        assert_eq!(at::<All>("/about", None), Routed::Redirect("/en/about".into()));
        assert_eq!(at::<All>("/", Some("ja")), Routed::Redirect("/ja".into()));
        // The table of the decision (#302): a page in Japanese only
        assert_eq!(at::<All>("/ja/campaign", None), page::<All>("/campaign", 1));
        assert_eq!(at::<All>("/en/campaign", None), Routed::NotFound);
        assert_eq!(at::<All>("/campaign", Some("ja")), Routed::Redirect("/ja/campaign".into()));
        assert_eq!(at::<All>("/campaign", Some("en")), Routed::Redirect("/ja/campaign".into()));
        assert_eq!(at::<All>("/unknown", Some("ja")), Routed::Path("/unknown", None), "no page: no redirect (the Gate answers 404)");
        // An unlocalized page and what is not a page stay at their paths
        assert_eq!(at::<All>("/status", Some("ja")), page::<All>("/status", 0));
        assert_eq!(at::<All>("/en/status", None), Routed::NotFound);
        assert_eq!(at::<All>("/feed.xml", Some("ja")), Routed::Path("/feed.xml", None));
    }

    /// Languages whose tags share a primary subtag: `enum Zh { En, #[locale(tag = "zh-Hans")] ZhHans,
    /// #[locale(tag = "zh-Hant")] ZhHant, #[locale(tag = "sr-Cyrl")] SrCyrl, #[locale(tag = "sr-Latn")] SrLatn }`
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Zh {
        En,
        ZhHans,
        ZhHant,
        SrCyrl,
        SrLatn,
    }
    impl Locale for Zh {
        const ALL: &'static [Self] = &[Zh::En, Zh::ZhHans, Zh::ZhHant, Zh::SrCyrl, Zh::SrLatn];
        const DEFAULT: Self = Zh::En;
        fn tag(self) -> &'static str {
            match self {
                Zh::En => "en",
                Zh::ZhHans => "zh-Hans",
                Zh::ZhHant => "zh-Hant",
                Zh::SrCyrl => "sr-Cyrl",
                Zh::SrLatn => "sr-Latn",
            }
        }
        fn prefix(self) -> Option<Prefix> {
            None
        }
        fn dir(self) -> Dir {
            Dir::Ltr
        }
    }

    #[test]
    fn accept_language_takes_off_one_subtag_at_a_time() {
        let every = PageLangs::EVERY;
        assert_eq!(choose::<Zh>(Some("zh-Hant-TW"), every), Some(2), "zh-Hant before zh");
        assert_eq!(choose::<Zh>(Some("sr-Latn-RS"), every), Some(4), "sr-Latn before sr");
        assert_eq!(choose::<Zh>(Some("zh-Hant-x-private"), every), Some(2), "a private use subtag goes with its x");
        assert_eq!(choose::<Zh>(Some("zh-HK"), every), Some(1), "the same primary subtag, else: the first in the enum");
        assert_eq!(choose::<Zh>(Some("zh-Hant-TW"), PageLangs::only(0b00011)), Some(1), "a page in zh-Hans only");
        assert_eq!(choose::<Zh>(Some("zh-Hant-TW, sr-Latn"), every), Some(2));
    }

    #[test]
    fn accept_language_is_read_by_weight() {
        let every = PageLangs::EVERY;
        assert_eq!(choose::<L>(Some("pt-BR"), every), Some(2));
        assert_eq!(choose::<L>(Some("pt"), every), Some(2), "a primary subtag matches a tag with a region");
        assert_eq!(choose::<L>(Some("ja-JP"), every), Some(1), "a region matches the language");
        assert_eq!(choose::<L>(Some("en;q=0.5, ja"), every), Some(1));
        assert_eq!(choose::<L>(Some("ja;q=0.5, en;q=0.5"), every), Some(1), "equal weights: the order of the header");
        assert_eq!(choose::<L>(Some("ja;q=0, fr"), every), Some(0), "q=0 is not wanted");
        assert_eq!(choose::<L>(Some("ja;q=2"), every), Some(0), "not a weight");
        assert_eq!(choose::<L>(Some("*"), every), Some(0));
        assert_eq!(choose::<L>(Some("en"), PageLangs::only(1 << 2)), Some(2), "the page's own language when the default is not one");
        assert_eq!(choose::<L>(Some("ja"), PageLangs::UNLOCALIZED), None);
        assert_eq!(quality("0.875"), Some(875));
        assert_eq!(quality("1.000"), Some(1000));
        assert_eq!(quality("0.1234"), None);
        assert_eq!(quality("1.5"), None);
    }

    #[test]
    fn the_fingerprint_is_what_the_declaration_decides() {
        assert_eq!(fingerprint::<L>(), fingerprint::<L>());
        assert_ne!(fingerprint::<L>(), fingerprint::<All>());
        assert_eq!(fingerprint::<L>().len(), 16);
        assert_eq!(prefix_of::<L>("PT-BR"), Some("pt-BR"));
        assert_eq!(prefix_of::<L>("en"), None);
    }

    #[test]
    fn the_language_being_rendered_is_put_back() {
        let ja = locale_of::<L>(1);
        let pt = locale_of::<L>(2);
        assert!(rendering_is_empty());
        render_in(Some(ja), || {
            assert_eq!(__page_lang(), "ja");
            render_in(Some(pt), || assert_eq!(__page_lang(), "pt-BR"));
            assert_eq!(__page_lang(), "ja", "a rendering inside another puts the outer language back");
            render_in(None, || assert_eq!(__page_lang(), "ja", "None leaves the language as it is"));
        });
        assert!(rendering_is_empty());
        let panicked = std::panic::catch_unwind(|| render_in(Some(ja), || panic!("a template that panics")));
        assert!(panicked.is_err());
        assert!(rendering_is_empty(), "put back when the rendering panics");

        with_page(ja, "/ja/about", &mut || {
            assert_eq!(page_locale(), Some(ja));
            with_page(pt, "/pt-br/about", &mut || assert_eq!(page_locale(), Some(pt)));
            assert_eq!(page_locale(), Some(ja));
        });
        assert_eq!(page_locale(), None);
    }
}
