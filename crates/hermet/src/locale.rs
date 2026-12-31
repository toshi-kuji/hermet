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

/// The runtime of a site with languages: only with the Cargo feature `locales`
#[cfg(feature = "locales")]
mod serve;
#[cfg(feature = "locales")]
pub use serve::*;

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
        Self::ALL
            .iter()
            .copied()
            .find(|l| l.tag().eq_ignore_ascii_case(tag))
    }

    /// A page's path without a language (`/articles/1`), checked: it starts with one `/`, has no query string and no
    /// fragment, has no segment `.` or `..`, and does not already start with a language's prefix (`/ja/articles/1` is
    /// refused, so that `Lang::Ja.url` never gives `/ja/ja/articles/1`).
    ///
    /// The last two are checked on the path as a browser and the Gate read it, with the `%xx` of letters, digits and
    /// `-._~` decoded ([`normalize_path`](crate::normalize_path)): `/%2e%2E/about` is `/../about`, which a browser would
    /// resolve to `/about` and so lose the language, and `/%6Aa/about` is `/ja/about`. The path is kept as it was written.
    fn path(path: &str) -> Result<PagePath<Self>, PagePathRefused> {
        let refused = |reason| {
            Err(PagePathRefused {
                path: path.to_string(),
                reason,
            })
        };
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
        if read
            .split('/')
            .any(|segment| segment == "." || segment == "..")
        {
            return refused(Refusal::DotSegment);
        }
        let first = read[1..].split('/').next().unwrap_or("");
        if let Some(l) = Self::ALL
            .iter()
            .find(|l| l.prefix().is_some_and(|p| p.0.eq_ignore_ascii_case(first)))
        {
            return refused(Refusal::HasPrefix(l.tag()));
        }
        Ok(PagePath {
            path: path.to_string(),
            _locale: PhantomData,
        })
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

    /// The purges of the page in every language of the site: a [`Purge::Page`](crate::Purge::Page) for each URL of
    /// [`Locale::urls`], for `deps.purge`. For a change that the page shows in every language, such as a translation
    /// added or removed (the links between the languages are in each). A change of one translation purges that language
    /// alone: `Purge::Page(Lang::Ja.url(&path))`. A 404 cached at a URL of a language the page was not in yet is purged
    /// with it.
    fn purges(path: &PagePath<Self>) -> Vec<crate::Purge> {
        Self::urls(path)
            .into_iter()
            .map(crate::Purge::Page)
            .collect()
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
        PagePath {
            path: self.path.clone(),
            _locale: PhantomData,
        }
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

/// The language the Gate passes to the Server Islands of a page: the page's (the default language on a page marked
/// `.unlocalized()`), `None` where there is none. Nothing without the feature `locales`, whose sites have no language
/// to pass.
#[cfg(feature = "locales")]
#[doc(hidden)]
pub type IslandLang = Option<PageLocale>;
/// The language the Gate passes to the Server Islands of a page: nothing without the feature `locales`.
#[cfg(not(feature = "locales"))]
#[doc(hidden)]
pub type IslandLang = ();

/// A Server Island's work, made and polled in the language of its page ([`made_in_language`]): the views it renders
/// write it. An Island that writes `{hermet:lang-field}` where no language is known ([`Watched`]) fails, as one that
/// returns an error does: it is logged, and its placeholder is kept.
#[cfg(feature = "locales")]
#[inline(always)]
pub(crate) fn island_in<'a>(
    lang: IslandLang,
    make: impl FnOnce() -> std::pin::Pin<
        Box<dyn std::future::Future<Output = worker::Result<Option<String>>> + 'a>,
    >,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = worker::Result<Option<String>>> + 'a>> {
    island_answer(watch(|| made_in_language(lang, make)))
}

/// What a Server Island answers once it is done ([`island_in`]).
#[cfg(feature = "locales")]
fn island_answer<'a>(
    work: Watched<'a, worker::Result<Option<String>>>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = worker::Result<Option<String>>> + 'a>> {
    Box::pin(async move {
        match work.await {
            (_, true) => Err(worker::Error::RustError(FIELD_WITHOUT_LANGUAGE.into())),
            (answer, false) => answer,
        }
    })
}

/// The language of the templates being written, for the Islands of a page a form shows again ([`crate::InvalidPage`]).
#[cfg(feature = "locales")]
#[inline(always)]
pub(crate) fn rendering_lang() -> IslandLang {
    rendering()
}

/// Without the feature `locales`, an Island's work is as it is.
#[cfg(not(feature = "locales"))]
#[inline(always)]
pub(crate) fn island_in<'a, T: 'a>(
    (): IslandLang,
    make: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>> {
    make()
}

/// The language type of a site that declares none: what the context types take when no language is written
/// (`context::Page` is `context::Page<NoLocale>`). A site does not write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoLocale {
    _no_value: (),
}

/// What the context of a page holds of its language: nothing on a site without languages ([`NoLocale`]), and the
/// language with the page's URL on a site with them. Hermet implements it for `NoLocale` and for every [`Locale`].
#[doc(hidden)]
#[cfg_attr(
    not(feature = "locales"),
    diagnostic::on_unimplemented(
        message = "a page or a Server Island that reads its language (`{Self}`) requires the `locales` feature of hermet",
        label = "a context with a language is for a site built with the feature `locales`",
        note = "enable it on the hermet dependency in Cargo.toml: features = [\"locales\"]"
    )
)]
pub trait SiteLocale: 'static {
    type Here: 'static;
    /// The language of the page a Server Island is on: nothing on a site without languages, the language on a site
    /// with them
    type Current: Copy + 'static;
    /// Whether this is a language type of a site ([`Locale`]) and not [`NoLocale`]
    const LOCALIZED: bool;
    fn here() -> Self::Here;
    /// The language the Gate passes to a Server Island ([`IslandLang`])
    fn current(lang: IslandLang) -> Self::Current;
    /// What a site with languages adds to the Gate and the Shared Renderer; `None` without languages
    #[cfg(feature = "locales")]
    fn hooks() -> Option<&'static LocaleHooks>;
    /// What a login flow or a login page adds on a site with languages; `None` without languages
    #[cfg(feature = "locales")]
    fn login_hooks() -> Option<&'static LoginHooks>;
}

impl SiteLocale for NoLocale {
    type Here = ();
    type Current = ();
    const LOCALIZED: bool = false;
    fn here() {}
    fn current(_: IslandLang) {}
    #[cfg(feature = "locales")]
    fn hooks() -> Option<&'static LocaleHooks> {
        None
    }
    #[cfg(feature = "locales")]
    fn login_hooks() -> Option<&'static LoginHooks> {
        None
    }
}

/// What `App::locales`, `Page::only_in` and `Page::unlocalized` ask of a type when the Cargo feature `locales` is off:
/// nothing has it, so a call does not compile, and says how to turn the feature on.
///
/// ```compile_fail,E0277
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
/// fn declare(app: hermet::App) -> hermet::App<Lang> { app.locales() }
/// ```
///
/// ```compile_fail,E0277
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
/// fn some(page: hermet::Page) { let _ = page.only_in([Lang::Ja]); }
/// ```
///
/// ```compile_fail,E0277
/// fn one(page: hermet::Page) { let _ = page.unlocalized(); }
/// ```
///
/// ```compile_fail,E0277
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
/// fn read(ctx: hermet::context::Page<Lang>) {}
/// ```
///
/// ```compile_fail,E0277
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
/// fn island(ctx: hermet::context::ServerIsland<Lang>) {}
/// ```
///
/// ```compile_fail
/// // {hermet:lang} and {hermet:dir} in a template
/// let _ = hermet::html!("testdata/html/Languages.html");
/// ```
///
/// What the feature leaves as it is:
///
/// ```
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)] enum Lang { #[locale(default)] En, Ja }
/// use hermet::Locale;
/// let article = Lang::path("/articles/1").unwrap();
/// assert_eq!(Lang::Ja.url(&article).as_str(), "/ja/articles/1");
/// ```
#[cfg(not(feature = "locales"))]
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this requires the `locales` feature of hermet",
    label = "`.locales()`, `.only_in(…)` and `.unlocalized()` are for a site built with the feature `locales`",
    note = "enable it on the hermet dependency in Cargo.toml: features = [\"locales\"]"
)]
pub trait LocalesFeature {}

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

#[cfg(test)]
pub(in crate::locale) mod tests {
    use super::*;

    // What the derive writes for `enum L { #[locale(default)] En, Ja, #[locale(tag = "pt-BR")] PtBr }`, by hand: the
    // derive itself is tested from outside the crate (tests/locale.rs), where `::hermet` is this crate
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::locale) enum L {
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
        for ok in [
            "/articles/1",
            "/docs/setup/",
            "/",
            "/japan/",
            "/jab",
            "/%E6%97%A5",
            "/.well-known/x",
            "/a..b/",
            "/.../",
            "/%2E%2E%2E/",
            "/%6Aapan/",
            "/%2Fja/x",
        ] {
            assert_eq!(
                L::path(ok).map(|p| p.as_str().to_string()),
                Ok(ok.to_string()),
                "{ok}"
            );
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
        assert_eq!(
            L::urls(&root).iter().map(Url::as_str).collect::<Vec<_>>(),
            ["/", "/ja", "/pt-br"]
        );
        let docs = L::path("/docs/setup/").unwrap();
        assert_eq!(L::Ja.url(&docs).as_str(), "/ja/docs/setup/");
        assert_eq!(L::from_tag("pt-br"), Some(L::PtBr));
        assert_eq!(L::from_tag("PT-BR"), Some(L::PtBr));
        assert_eq!(L::from_tag("fr"), None);
        assert_eq!((Dir::Ltr.as_str(), Dir::Rtl.as_str()), ("ltr", "rtl"));
    }
}
