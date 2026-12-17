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
//! assert_eq!(Lang::PtBr.prefix(), Some("pt-br"));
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
    /// it has no prefix.
    fn prefix(self) -> Option<&'static str>;

    /// The direction of the language's text, for `dir` on `<html>`.
    fn dir(self) -> Dir;

    /// The language of a tag from outside (a row, a queue's message), in any case (`pt-br` is `pt-BR`). `None` for a tag
    /// that is no language of the site.
    fn from_tag(tag: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|l| l.tag().eq_ignore_ascii_case(tag))
    }

    /// A page's path without a language (`/articles/1`), checked: it starts with one `/`, has no query string and no
    /// fragment, and does not already start with a language's prefix (`/ja/articles/1` is refused, so that
    /// `Lang::Ja.url` never gives `/ja/ja/articles/1`).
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
        let first = path[1..].split('/').next().unwrap_or("");
        if let Some(l) = Self::ALL.iter().find(|l| l.prefix().is_some_and(|p| p.eq_ignore_ascii_case(first))) {
            return refused(Refusal::HasPrefix(l.tag()));
        }
        Ok(PagePath { path: path.to_string(), _locale: PhantomData })
    }

    /// The URL of the page in this language: the path with the language's prefix (`/ja/articles/1`), or the path itself
    /// for a language without a prefix. The page's root is `/ja/`.
    fn url(self, path: &PagePath<Self>) -> Url {
        match self.prefix() {
            None => Url(path.path.clone()),
            Some(prefix) => Url(format!("/{prefix}{}", path.path)),
        }
    }

    /// The URL of the page in every language of the site, in the order of [`Locale::ALL`], whether the page exists in
    /// each or not: right for a purge, and not the list to write links from.
    fn urls(path: &PagePath<Self>) -> Vec<Url> {
        Self::ALL.iter().map(|l| l.url(path)).collect()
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
        fn prefix(self) -> Option<&'static str> {
            match self {
                L::En => None,
                L::Ja => Some("ja"),
                L::PtBr => Some("pt-br"),
            }
        }
        fn dir(self) -> Dir {
            Dir::Ltr
        }
    }

    /// The table of Issue #302: what `Lang::path` accepts and refuses
    #[test]
    fn a_path_is_a_page_without_a_language() {
        for ok in ["/articles/1", "/docs/setup/", "/", "/japan/", "/jab", "/%E6%97%A5"] {
            assert_eq!(L::path(ok).map(|p| p.as_str().to_string()), Ok(ok.to_string()), "{ok}");
        }
        for (bad, says) in [
            ("/ja/articles/1", "prefix of the language ja"),
            ("/ja", "prefix of the language ja"),
            ("/JA/x", "prefix of the language ja"),
            ("/pt-br/x", "prefix of the language pt-BR"),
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
        assert_eq!(L::urls(&root).iter().map(Url::as_str).collect::<Vec<_>>(), ["/", "/ja/", "/pt-br/"]);
        let docs = L::path("/docs/setup/").unwrap();
        assert_eq!(L::Ja.url(&docs).as_str(), "/ja/docs/setup/");
        assert_eq!(L::from_tag("pt-br"), Some(L::PtBr));
        assert_eq!(L::from_tag("PT-BR"), Some(L::PtBr));
        assert_eq!(L::from_tag("fr"), None);
        assert_eq!((Dir::Ltr.as_str(), Dir::Rtl.as_str()), ("ltr", "rtl"));
    }
}
