//! EXPERIMENT (#302, #316, #317): the languages of a site as a type. A proof of the public API, not the feature: the
//! routing below is the smallest that lets the types be tried in a real site (a page with a language type is copied
//! once per language when it is added to the manifest).

use crate::{Purge, Url};

/// The language type of a site, or [`NoLocale`] for a site that declares none. A site does not implement it:
/// `#[derive(hermet::Locale)]` does.
pub trait SiteLocale: Copy + 'static {
    /// What tells two language types apart in a check at compile time. Empty for [`NoLocale`].
    #[doc(hidden)]
    const __ID: &'static str;
    #[doc(hidden)]
    fn __at(index: u8) -> Self;
}

/// A site that declares no language: the type argument of `context::Page`, `context::ServerIsland` and `App` when
/// none is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoLocale;

impl SiteLocale for NoLocale {
    const __ID: &'static str = "";
    fn __at(_index: u8) -> Self {
        NoLocale
    }
}

/// The direction a language is written in, for `dir` on `<html>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Ltr,
    Rtl,
}

impl Dir {
    pub fn as_str(self) -> &'static str {
        match self {
            Dir::Ltr => "ltr",
            Dir::Rtl => "rtl",
        }
    }
}

/// The languages of a site: `#[derive(hermet::Locale)]` on an enum. The derive also gives the enum each of these as a
/// method of its own, so a site calls `Lang::path(…)`, `Lang::Ja.url(…)` without bringing this trait into scope.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not the language type of a site",
    note = "the languages of a site are an enum with `#[derive(hermet::Locale)]`, given to the manifest once: `App::new(…).locales::<Lang>()`"
)]
pub trait Locale: SiteLocale + PartialEq + std::fmt::Debug {
    /// Every language of the site, in the order of the enum.
    const ALL: &'static [Self];
    /// The language marked `#[locale(default)]`.
    const DEFAULT: Self;
    /// Whether the default language has a prefix in its URLs too (`#[locale(prefix = "all")]` on the enum).
    const PREFIX_ON_DEFAULT: bool;

    /// The BCP 47 tag (`pt-BR`): `<html lang>`, `hreflang`.
    fn tag(self) -> &'static str;
    #[doc(hidden)]
    fn __lowercase_tag(self) -> &'static str;

    /// The first segment of this language's URLs (`pt-br`), or `None` for the default language without a prefix.
    fn prefix(self) -> Option<&'static str> {
        (Self::PREFIX_ON_DEFAULT || self != Self::DEFAULT).then(|| self.__lowercase_tag())
    }

    /// Right to left for the languages written so, known from the tag.
    fn dir(self) -> Dir {
        let language = self.__lowercase_tag().split('-').next().unwrap_or_default();
        if matches!(language, "ar" | "he" | "fa" | "ur" | "ps" | "sd" | "yi" | "dv" | "ckb" | "ug") {
            Dir::Rtl
        } else {
            Dir::Ltr
        }
    }

    /// The language of a tag from outside (a row, a queue's message). The case of the tag does not matter.
    fn from_tag(tag: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|l| l.__lowercase_tag().eq_ignore_ascii_case(tag))
    }

    /// A page's path without a language, checked: `Lang::path("/articles/1")?`.
    fn path(path: &str) -> Result<PagePath<Self>, PagePathRefused> {
        PagePath::new(path)
    }

    /// The URL of a page in this language: `/ja/articles/1`.
    fn url(self, path: &PagePath<Self>) -> Url {
        let written = match self.prefix() {
            Some(prefix) if path.path == "/" => format!("/{prefix}"),
            Some(prefix) => format!("/{prefix}{}", path.path),
            None => path.path.clone(),
        };
        Url::local(&written).expect("a checked path with a language's prefix is a local URL")
    }

    /// The URL of a page in every language of the site, whether the page exists there or not.
    fn urls(path: &PagePath<Self>) -> Vec<(Self, Url)> {
        Self::ALL.iter().map(|l| (*l, l.url(path))).collect()
    }

    /// The purges of a page in every language of the site: `deps.purge(&Lang::purges(&article)).await?`.
    fn purges(path: &PagePath<Self>) -> Vec<Purge> {
        Self::ALL.iter().map(|l| Purge::Page(l.url(path))).collect()
    }
}

/// A page's path without a language (`/articles/1`), for the language type `L`. Made with `Lang::path(…)`.
pub struct PagePath<L> {
    path: String,
    _locale: std::marker::PhantomData<fn() -> L>,
}

impl<L> Clone for PagePath<L> {
    fn clone(&self) -> Self {
        PagePath { path: self.path.clone(), _locale: std::marker::PhantomData }
    }
}

impl<L> std::fmt::Debug for PagePath<L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PagePath({:?})", self.path)
    }
}

impl<L> PartialEq for PagePath<L> {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

/// Why `Lang::path` refused a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PagePathRefused {
    /// Not a path of this site: it does not start with one `/`, or it has `\` or a control character.
    NotAPath,
    /// It has a query string or a fragment: it names a page, and a page has neither.
    QueryOrFragment,
    /// It already starts with the prefix of this language.
    HasLanguage(&'static str),
}

impl std::fmt::Display for PagePathRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PagePathRefused::NotAPath => f.write_str("not a path of this site: a page's path starts with one /"),
            PagePathRefused::QueryOrFragment => f.write_str("a page's path has no query string and no fragment"),
            PagePathRefused::HasLanguage(prefix) => write!(f, "the path already starts with a language (/{prefix}): give the path without a language"),
        }
    }
}

impl std::error::Error for PagePathRefused {}

impl From<PagePathRefused> for worker::Error {
    fn from(why: PagePathRefused) -> Self {
        worker::Error::RustError(why.to_string())
    }
}

impl<L: Locale> PagePath<L> {
    fn new(path: &str) -> Result<Self, PagePathRefused> {
        if path.contains(['?', '#']) {
            return Err(PagePathRefused::QueryOrFragment);
        }
        if Url::local(path).is_none() {
            return Err(PagePathRefused::NotAPath);
        }
        let first = path[1..].split('/').next().unwrap_or_default();
        // Every language's prefix, the default's too: /en/about is not a path without a language on a site whose
        // default has no prefix either (it would be read as one the day the site gives every language a prefix)
        if let Some(l) = L::ALL.iter().find(|l| l.__lowercase_tag() == first) {
            return Err(PagePathRefused::HasLanguage(l.__lowercase_tag()));
        }
        Ok(PagePath { path: path.to_string(), _locale: std::marker::PhantomData })
    }

    pub(crate) fn of_page(path: &str) -> Self {
        PagePath { path: path.to_string(), _locale: std::marker::PhantomData }
    }

    /// The path as written, without a language.
    pub fn as_str(&self) -> &str {
        &self.path
    }
}

/// Whether two ids are the same, at compile time (`==` on `str` is not usable there).
#[doc(hidden)]
pub const fn same_id(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The context types: what an entry point receives, as one value (#316, #317).
pub mod context {
    use super::{Locale, NoLocale, PagePath, SiteLocale};
    use crate::{GetDeps, Member, Query, RouteParams, Session, Shared, Url};
    use std::marker::PhantomData;

    macro_rules! page_context {
        ($(#[$doc:meta])* $name:ident { $($field:ident: $ty:ty => $(#[$fdoc:meta])* $getter:ident),* }) => {
            $(#[$doc])*
            pub struct $name<L: SiteLocale = NoLocale> {
                pub(crate) params: RouteParams,
                $(pub(crate) $field: $ty,)*
                pub(crate) _locale: PhantomData<L>,
            }

            impl<L: SiteLocale> $name<L> {
                /// The values of the route's `{name}` parts.
                pub fn params(&self) -> &RouteParams {
                    &self.params
                }
                $($(#[$fdoc])* pub fn $getter(&self) -> &$ty {
                    &self.$field
                })*
            }

            impl<L: Locale> $name<L> {
                /// The language this page is rendered in: the language of its URL.
                pub fn locale(&self) -> L {
                    L::__at(self.params.page_locale().0)
                }

                /// This page's path without a language (`/articles/1`).
                pub fn page_path(&self) -> PagePath<L> {
                    PagePath::of_page(self.params.page_locale().1)
                }

                /// This page's URL, in the language it is rendered in.
                pub fn url(&self) -> Url {
                    self.locale().url(&self.page_path())
                }

                /// The URL this page has in another language. That the URL can be made does not say the page exists
                /// there: which languages a page exists in is the site's data (#304).
                pub fn url_in(&self, locale: L) -> Url {
                    locale.url(&self.page_path())
                }
            }
        };
    }

    page_context! {
        /// What a page's `load` receives, on a page that reads the data shared outside the deploy (`Shared`).
        Page { shared: Shared => /** The data shared outside the deploy (D1, KV, R2), read only. */ shared }
    }
    page_context! {
        /// What a page's `load` receives, on a page that uses only what is deployed with the code: it can be shared
        /// until the next deploy, or generated at build time.
        BundledPage {}
    }
    page_context! {
        /// What a page's `load` receives, on a page per member type that reads `Shared`.
        MemberPage { shared: Shared => /** The data shared outside the deploy (D1, KV, R2), read only. */ shared, member: Member => /** The member type this page is rendered for. */ member }
    }
    page_context! {
        /// What a page's `load` receives, on a page per member type that uses only what is deployed with the code.
        BundledMemberPage { member: Member => /** The member type this page is rendered for. */ member }
    }

    /// `context::ServerIsland<context::WithQuery>`: the Island also receives the part of the page's query it declared
    /// (`with query(…)` in the template). With a language: `context::ServerIsland<context::WithQuery<Lang>>`.
    pub struct WithQuery<L: SiteLocale = NoLocale>(PhantomData<L>);

    /// What the type argument of [`ServerIsland`] can be: a language type, [`WithQuery`], or nothing.
    #[doc(hidden)]
    pub trait IslandKind: 'static {
        type Locale: SiteLocale;
    }
    impl<L: SiteLocale> IslandKind for L {
        type Locale = L;
    }
    impl<L: SiteLocale> IslandKind for WithQuery<L> {
        type Locale = L;
    }

    /// What a Server Island's render function receives.
    pub struct ServerIsland<K: IslandKind = NoLocale> {
        pub(crate) deps: GetDeps,
        pub(crate) session: Option<Session>,
        pub(crate) params: RouteParams,
        pub(crate) query: Query,
        pub(crate) _kind: PhantomData<K>,
    }

    impl<K: IslandKind> ServerIsland<K> {
        /// The bindings and the cookies of the request.
        pub fn deps(&self) -> &GetDeps {
            &self.deps
        }
        /// The visitor's session, if they have one.
        pub fn session(&self) -> Option<&Session> {
            self.session.as_ref()
        }
        /// The values of the `{name}` parts of the page's route.
        pub fn params(&self) -> &RouteParams {
            &self.params
        }
    }

    impl<L: Locale> ServerIsland<L> {
        /// The language of the page this Island is on.
        pub fn locale(&self) -> L {
            L::__at(self.params.page_locale().0)
        }
    }

    impl<L: Locale> ServerIsland<WithQuery<L>> {
        /// The language of the page this Island is on.
        pub fn locale(&self) -> L {
            L::__at(self.params.page_locale().0)
        }
    }

    impl<L: SiteLocale> ServerIsland<WithQuery<L>> {
        /// The names of the page's query this Island declared, and no others.
        pub fn query(&self) -> &Query {
            &self.query
        }
    }
}
