//! Pages from a folder of Markdown, generated at build time (`App::markdown`; Issues #301 and #347).
//!
//! The site declares a folder in its manifest, with the function that puts a page in its template: Hermet's standard
//! page ([`page`]), or a function of the site's own.
//!
//! ```ignore
//! App::new(hermet::generated!())
//!     .markdown(hermet::markdown!("content/docs").at("/docs/"), hermet::markdown::page)
//!     .markdown(hermet::markdown!("content/blog").at("/blog/"), pages::post::page)
//! ```
//!
//! A site starts from Markdown alone, and adds one thing at each step: a `style.css` at the folder's root changes how
//! the pages look, a `layout.html` there changes the HTML around the content, and a page function of its own changes
//! what a page is made of.
//!
//! The render program of static generation (`hermet::render_main!`) reads the folder, converts each file and writes
//! the page, with the same checks as every generated page. Nothing of this is in the Worker: on wasm32,
//! `App::markdown` keeps neither the folder nor the function, and the converter is a dependency of the build machine
//! alone.
//!
//! What is read is a fixed list, written here and in the README, so that what the build accepts does not change with a
//! new release of the parser (its version is pinned too): CommonMark, tables, footnotes, and the language of a fenced
//! code block. HTML written in a file stops the build, with the file and the line.

/// The labels written by `{nav}` and `{pagination}` on Hermet's standard page ([`page`]): the accessible names of
/// `<nav class="md-nav">` and `<nav class="md-pagination">`, and the visible text before the links to the previous and
/// next pages.
///
/// Defaults to English (`Pages`, `Previous and next`, `Previous`, `Next`). Start from [`Labels::new`] (or
/// [`Labels::ENGLISH`]) and override labels with its setter methods, so labels added in future releases keep their
/// defaults without breaking existing code:
///
/// ```
/// use hermet::markdown::Labels;
///
/// const JA: Labels = Labels::new()
///     .nav("ページ一覧")
///     .pagination("前後のページ")
///     .previous("前へ")
///     .next("次へ");
/// assert_ne!(JA, Labels::ENGLISH);
/// ```
///
/// Fields are private, so a struct literal does not compile:
///
/// ```compile_fail
/// let _ = hermet::markdown::Labels { nav: "a", pagination: "b", previous: "c", next: "d" };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Labels {
    /// `aria-label` of `<nav class="md-nav">` (default `"Pages"`)
    nav: &'static str,
    /// `aria-label` of `<nav class="md-pagination">` (default `"Previous and next"`)
    pagination: &'static str,
    /// Visible label inside `<span>` of the link to the previous page (default `"Previous"`)
    previous: &'static str,
    /// Visible label inside `<span>` of the link to the next page (default `"Next"`)
    next: &'static str,
    /// Whether each label is still Hermet's built-in English default (not overridden by a setter)
    nav_default: bool,
    pagination_default: bool,
    previous_default: bool,
    next_default: bool,
}

impl Labels {
    /// The default English labels: `"Pages"`, `"Previous and next"`, `"Previous"`, and `"Next"`.
    pub const ENGLISH: Labels = Labels {
        nav: "Pages",
        pagination: "Previous and next",
        previous: "Previous",
        next: "Next",
        nav_default: true,
        pagination_default: true,
        previous_default: true,
        next_default: true,
    };

    /// Starts with the default English labels ([`Labels::ENGLISH`]). Override individual labels with [`Labels::nav`],
    /// [`Labels::pagination`], [`Labels::previous`], and [`Labels::next`].
    pub const fn new() -> Labels {
        Self::ENGLISH
    }

    /// Sets `aria-label` of `<nav class="md-nav">` (default `"Pages"`).
    pub const fn nav(mut self, label: &'static str) -> Labels {
        self.nav = label;
        self.nav_default = false;
        self
    }

    /// Sets `aria-label` of `<nav class="md-pagination">` (default `"Previous and next"`).
    pub const fn pagination(mut self, label: &'static str) -> Labels {
        self.pagination = label;
        self.pagination_default = false;
        self
    }

    /// Sets the visible label inside `<span>` of the link to the previous page (default `"Previous"`).
    pub const fn previous(mut self, label: &'static str) -> Labels {
        self.previous = label;
        self.previous_default = false;
        self
    }

    /// Sets the visible label inside `<span>` of the link to the next page (default `"Next"`).
    pub const fn next(mut self, label: &'static str) -> Labels {
        self.next = label;
        self.next_default = false;
        self
    }
}

impl Default for Labels {
    fn default() -> Self {
        Self::ENGLISH
    }
}

/// Marker type for a folder without custom `.labels(…)` (accepted on any site, with or without languages).
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct NoLabels;

/// Label configuration for a folder given fixed [`Labels`] (for a site without languages).
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct FixedLabels {
    #[cfg(not(target_arch = "wasm32"))]
    labels: Labels,
}

/// Label configuration for a folder given a per-language function `Fn(L) -> Labels` (for a site with languages).
#[doc(hidden)]
pub struct PerLanguage<L> {
    #[cfg(not(target_arch = "wasm32"))]
    labels: std::rc::Rc<dyn Fn(usize) -> Labels>,
    _locale: std::marker::PhantomData<fn() -> L>,
}

impl<L> Clone for PerLanguage<L> {
    fn clone(&self) -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            labels: self.labels.clone(),
            _locale: std::marker::PhantomData,
        }
    }
}

impl<L> std::fmt::Debug for PerLanguage<L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PerLanguage").finish_non_exhaustive()
    }
}

/// Type-erased label configuration kept in `MarkdownFolder` after `App::markdown` checks the language type.
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub struct ErasedLabels(ErasedLabelsInner);

#[cfg(not(target_arch = "wasm32"))]
enum ErasedLabelsInner {
    None,
    Fixed(Labels),
    PerLanguage(std::rc::Rc<dyn Fn(usize) -> Labels>),
}

/// Internal label-resolution interface implemented for [`NoLabels`], [`FixedLabels`], [`PerLanguage`], and [`ErasedLabels`].
#[doc(hidden)]
pub trait LabelsSpec {
    #[cfg(not(target_arch = "wasm32"))]
    fn has_labels(&self) -> bool;
    #[cfg(not(target_arch = "wasm32"))]
    fn labels_for(&self, language_index: Option<usize>) -> Option<Labels>;
    #[cfg(not(target_arch = "wasm32"))]
    fn into_erased(self) -> ErasedLabels;
}

impl LabelsSpec for NoLabels {
    #[cfg(not(target_arch = "wasm32"))]
    fn has_labels(&self) -> bool {
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn labels_for(&self, _language_index: Option<usize>) -> Option<Labels> {
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn into_erased(self) -> ErasedLabels {
        ErasedLabels(ErasedLabelsInner::None)
    }
}

impl LabelsSpec for FixedLabels {
    #[cfg(not(target_arch = "wasm32"))]
    fn has_labels(&self) -> bool {
        true
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn labels_for(&self, _language_index: Option<usize>) -> Option<Labels> {
        Some(self.labels)
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn into_erased(self) -> ErasedLabels {
        ErasedLabels(ErasedLabelsInner::Fixed(self.labels))
    }
}

impl<L> LabelsSpec for PerLanguage<L> {
    #[cfg(not(target_arch = "wasm32"))]
    fn has_labels(&self) -> bool {
        true
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn labels_for(&self, language_index: Option<usize>) -> Option<Labels> {
        Some((self.labels)(language_index.unwrap_or(0)))
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn into_erased(self) -> ErasedLabels {
        ErasedLabels(ErasedLabelsInner::PerLanguage(self.labels))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl LabelsSpec for ErasedLabels {
    fn has_labels(&self) -> bool {
        !matches!(self.0, ErasedLabelsInner::None)
    }
    fn labels_for(&self, language_index: Option<usize>) -> Option<Labels> {
        match &self.0 {
            ErasedLabelsInner::None => None,
            ErasedLabelsInner::Fixed(labels) => Some(*labels),
            ErasedLabelsInner::PerLanguage(f) => Some(f(language_index.unwrap_or(0))),
        }
    }
    fn into_erased(self) -> ErasedLabels {
        self
    }
}

/// What [`Markdown::labels`] accepts:
/// - a [`Labels`] value on a site without languages (`App`), or
/// - a function `Fn(L) -> Labels + 'static` on a site with languages (`App<L>`), typically a `match` on `L`.
pub trait IntoLabels<M> {
    #[doc(hidden)]
    fn into_spec(self) -> M;
}

impl IntoLabels<FixedLabels> for Labels {
    fn into_spec(self) -> FixedLabels {
        #[cfg(target_arch = "wasm32")]
        let _ = self;
        FixedLabels {
            #[cfg(not(target_arch = "wasm32"))]
            labels: self,
        }
    }
}

impl<L: crate::Locale, F: Fn(L) -> Labels + 'static> IntoLabels<PerLanguage<L>> for F {
    fn into_spec(self) -> PerLanguage<L> {
        #[cfg(target_arch = "wasm32")]
        let _ = self;
        PerLanguage {
            #[cfg(not(target_arch = "wasm32"))]
            labels: std::rc::Rc::new(move |index| {
                let lang = L::ALL.get(index).copied().unwrap_or(L::DEFAULT);
                self(lang)
            }),
            _locale: std::marker::PhantomData,
        }
    }
}

/// The label-language types a site with language type `Site` accepts in `App::markdown`:
/// - [`NoLabels`] (no `.labels(…)` configured) on any site,
/// - [`FixedLabels`] (`.labels(Labels)`) on a site without languages (`App`),
/// - [`PerLanguage<Site>`] (`.labels(|lang| …)`) on a site with languages (`App<Site>`).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a Markdown folder with labels `{Self}` cannot be added to an `App<{Site}>`",
    label = "the folder's `.labels(…)` does not match the site's language type",
    note = "on a site with languages (`App<Lang>`), pass a function of the language: `.labels(|lang| match lang {{ ... }})`",
    note = "on a site without languages (`App`), pass a `hermet::markdown::Labels` value: `.labels(Labels::new().nav(\"…\")...)`"
)]
pub trait MarkdownOf<Site>: LabelsSpec {}
impl<S: crate::locale::SiteLocale> MarkdownOf<S> for NoLabels {}
impl MarkdownOf<crate::NoLocale> for FixedLabels {}
#[cfg(feature = "locales")]
impl<L: crate::Locale> MarkdownOf<L> for PerLanguage<L> {}

/// A folder of Markdown files whose pages are generated at build time. Made by [`crate::markdown!`] and given to
/// `App::markdown`.
#[derive(Clone, Copy, Debug)]
pub struct Markdown<Lc = NoLabels> {
    /// The folder, from the package root of the site (`CARGO_MANIFEST_DIR`). Empty in the Worker's build
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    dir: &'static str,
    /// The folder as the site wrote it (`content/docs`), for the messages. Empty in the Worker's build
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    written: &'static str,
    /// Where the folder's pages are served: `/` by default
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    at: &'static str,
    /// A page missing in a language stops the build (`.require_all_languages()`)
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    all_languages: bool,
    /// Custom labels for `{nav}` and `{pagination}` on Hermet's standard page (`NoLabels` uses default English labels).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    labels: Lc,
}

impl Markdown {
    #[doc(hidden)]
    pub const fn __folder(dir: &'static str, written: &'static str) -> Markdown {
        Markdown {
            dir,
            written,
            at: "/",
            all_languages: false,
            labels: NoLabels,
        }
    }
}

impl<Lc> Markdown<Lc> {
    /// The folder as the site wrote it, for the messages.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn shown(&self) -> &'static str {
        self.written
    }

    /// Where the folder's pages are served (default `/`): with `.at("/docs/")`, `setup.md` is the page `/docs/setup/`
    /// and `index.md` is `/docs/`. It starts and ends with `/`, and holds the characters of a generated URL
    /// (letters and digits, `-._~` and `/`): the render program stops on another value.
    pub const fn at(mut self, prefix: &'static str) -> Markdown<Lc> {
        self.at = prefix;
        self
    }

    /// The labels written by `{nav}` and `{pagination}` on Hermet's standard page ([`page`]), in the language of the
    /// folder's pages. Without it, Hermet writes the default English labels (`Pages`, `Previous and next`, `Previous`,
    /// `Next`), tagged with `lang="en"` on non-English layouts.
    ///
    /// - On a site without languages (`App`), pass a [`Labels`] value:
    ///   `.labels(Labels::new().nav("…").pagination("…").previous("…").next("…"))`.
    /// - On a site with languages (`App<Lang>`), pass a function of the site's language type:
    ///   `.labels(|lang| match lang { Lang::En => Labels::ENGLISH, Lang::Ja => Labels::new()... })`.
    ///
    /// On a folder with a page function of the site's own (instead of [`page`]), `.labels(…)` is not used and the
    /// build writes a warning.
    ///
    /// Passing a single [`Labels`] value on a site with languages does not compile:
    ///
    /// ```compile_fail
    /// # #[derive(Clone, Copy, Debug, PartialEq, Eq, hermet::Locale)]
    /// # enum Lang { #[locale(default)] En, Ja }
    /// # static GEN: hermet::Generated = hermet::Generated { head: "", csp: "", form_redirects: &[], fixed_files: &[], public_origin: None, base_path: "", page_scripts: &[], files: &[], html_key: "", websocket_classes: None, page_styles: &[], lazy_head: None };
    /// let _ = hermet::App::new(&GEN)
    ///     .locales::<Lang>()
    ///     .markdown(
    ///         hermet::markdown!("content").labels(hermet::markdown::Labels::new().nav("ページ")),
    ///         hermet::markdown::page,
    ///     );
    /// ```
    pub fn labels<M, I: IntoLabels<M>>(self, labels: I) -> Markdown<M> {
        Markdown {
            dir: self.dir,
            written: self.written,
            at: self.at,
            all_languages: self.all_languages,
            labels: labels.into_spec(),
        }
    }

    /// On a site with languages, a page that is in one language and not in another stops the build, with the files
    /// missing. Without it, the build lists them as a warning, and their URLs in that language are 404.
    pub const fn require_all_languages(mut self) -> Markdown<Lc> {
        self.all_languages = true;
        self
    }

    /// Where the folder's pages are served, as `.at(…)` gave it.
    #[cfg(feature = "locales")]
    pub(crate) fn served_at(&self) -> &'static str {
        self.at
    }
}

impl<Lc: LabelsSpec> Markdown<Lc> {
    /// Erases the label language type after `App::markdown` has checked it against the site's language type.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn erase(self) -> Markdown<ErasedLabels> {
        Markdown {
            dir: self.dir,
            written: self.written,
            at: self.at,
            all_languages: self.all_languages,
            labels: self.labels.into_erased(),
        }
    }
}

/// A language of the site, as a folder of Markdown reads it on a site with languages: the folder named with its tag
/// holds its pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) struct FolderLanguage {
    /// Its index in `Locale::ALL`
    pub(crate) index: usize,
    /// Its tag as declared (`pt-BR`): the name of its folder, and `<html lang>`
    pub(crate) tag: &'static str,
    /// `ltr` or `rtl`: `<html dir>`
    pub(crate) dir: &'static str,
    /// The first segment of its URLs, or `None` (the default language without a prefix)
    pub(crate) prefix: Option<&'static str>,
    /// The site's default language
    pub(crate) default: bool,
}

/// A folder of Markdown files in the site's package, whose pages are generated at build time: give it to
/// `App::markdown` with the function that puts a page in its template.
///
/// ```ignore
/// .markdown(hermet::markdown!("content/docs").at("/docs/"), pages::doc::page)
/// ```
///
/// The path is from the package's root (the folder of its `Cargo.toml`). The render program reads the folder each time
/// it runs. The Worker's build keeps nothing of it.
#[macro_export]
macro_rules! markdown {
    ($dir:literal) => {{
        // Check at the declaration, without scanning the site's Rust source. A separate
        // render package may compile this manifest without the Worker's build script.
        const _: () = {
            if let Some(mode) = option_env!("HERMET_BUILD_PRERENDER") {
                assert!(
                    matches!(mode.as_bytes(), b"1"),
                    "hermet::markdown! requires Build::prerender() in cloudflare.rs for this mode"
                );
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let folder =
            $crate::Markdown::__folder(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir), $dir);
        #[cfg(target_arch = "wasm32")]
        let folder = $crate::Markdown::__folder("", "");
        folder
    }};
}

/// One page of a folder of Markdown, as the folder's list holds it ([`MarkdownPage::pages`]): for a navigation, a list
/// of posts, and the pages before and after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownEntry {
    url: String,
    title: String,
    description: Option<String>,
    order: Option<i64>,
    source: String,
    source_hash: String,
}

impl MarkdownEntry {
    /// The page's URL: `/docs/setup/`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The title: `title` at the top of the file, or the text of its first `#` heading.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// `description` at the top of the file, if it has one.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// `order` at the top of the file, if it has one.
    pub fn order(&self) -> Option<i64> {
        self.order
    }

    /// The file, from the folder: `guide/setup.md`, and `ja/guide/setup.md` on a site with languages.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The SHA-256 of the file as it is on disk, in lowercase hex: it changes when the file does.
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
}

/// A page of a folder of Markdown, given to the site's function that puts it in a template (`App::markdown`).
///
/// On a site with languages (`App::locales`), it is `MarkdownPage<Lang>`, with the site's language type, as a page's
/// load takes `context::Page<Lang>`: [`MarkdownPage::locale`] is the page's language, and the list of pages, the pages
/// before and after and the navigation are those of that language.
pub struct MarkdownPage<L = crate::NoLocale> {
    /// The pages of the page's language
    pages: std::rc::Rc<[MarkdownEntry]>,
    index: usize,
    body: crate::TrustedHtml,
    /// The language of the page, on a site with languages
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    language: Option<FolderLanguage>,
    /// The page's URL in each language of the site (by index in `Locale::ALL`), `None` where it is not. Empty on a site
    /// without languages
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    urls: std::rc::Rc<[Option<String>]>,
    /// The page's URL without its language (`/docs/setup/` for `/ja/docs/setup/`): what the routes are checked with
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    path: String,
    /// What the standard page is made with, for a folder given to `App::markdown` with [`page`]
    #[cfg(not(target_arch = "wasm32"))]
    standard: Option<std::rc::Rc<read::Standard>>,
    _locale: std::marker::PhantomData<fn() -> L>,
}

impl<L> Clone for MarkdownPage<L> {
    fn clone(&self) -> Self {
        self.retyped()
    }
}

impl<L> std::fmt::Debug for MarkdownPage<L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarkdownPage")
            .field("url", &self.url())
            .field("language", &self.language.map(|l| l.tag))
            .finish_non_exhaustive()
    }
}

pub(crate) mod images;
pub use images::Image;

impl<L> MarkdownPage<L> {
    /// The same page with another language type: what the site's function is given, and what the standard page keeps
    pub(crate) fn retyped<M>(&self) -> MarkdownPage<M> {
        MarkdownPage {
            pages: self.pages.clone(),
            index: self.index,
            body: self.body.clone(),
            language: self.language,
            urls: self.urls.clone(),
            path: self.path.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            standard: self.standard.clone(),
            _locale: std::marker::PhantomData,
        }
    }

    /// The page's URL without its language: `/docs/setup/` for `/ja/docs/setup/`, and the URL itself on a site without
    /// languages.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// The URL of this page in each language of the site, in the order of its declaration: `None` where the folder has
    /// no such page. Empty on a site without languages.
    #[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
    pub(crate) fn urls(&self) -> &[Option<String>] {
        &self.urls
    }

    /// The page's language, as the folder read it.
    #[cfg(all(feature = "locales", not(target_arch = "wasm32")))]
    pub(crate) fn language(&self) -> Option<FolderLanguage> {
        self.language
    }
}

impl<L: crate::Locale> MarkdownPage<L> {
    /// The page's language: the language of its folder (`ja/`).
    pub fn locale(&self) -> L {
        self.language
            .and_then(|language| L::ALL.get(language.index).copied())
            .unwrap_or(L::DEFAULT)
    }

    /// The URL of this page in another language (the file at the same path in that language's folder), or `None` when
    /// the page is not in that language: for links between languages. `page.url_in(page.locale())` is
    /// `Some(page.url())`.
    pub fn url_in(&self, language: L) -> Option<&str> {
        let index = L::ALL.iter().position(|l| *l == language)?;
        self.urls.get(index)?.as_deref()
    }
}

impl<L> MarkdownPage<L> {
    /// This page in the folder's list.
    pub fn entry(&self) -> &MarkdownEntry {
        &self.pages[self.index]
    }

    /// The page's URL: `/docs/setup/`.
    pub fn url(&self) -> &str {
        self.entry().url()
    }

    /// The title: `title` at the top of the file, or the text of its first `#` heading. For `<title>`.
    pub fn title(&self) -> &str {
        self.entry().title()
    }

    /// `description` at the top of the file, if it has one. For `<meta name="description">`.
    pub fn description(&self) -> Option<&str> {
        self.entry().description()
    }

    /// The converted Markdown, checked against the allowlist of trusted HTML: a template's `{field}` takes it as
    /// element content.
    pub fn body(&self) -> crate::TrustedHtml {
        self.body.clone()
    }

    /// Render the checked Markdown body with layout for selected standalone images.
    /// The callback sees the root-relative image URL. Return None for ordinary images.
    /// Inline and linked images are left alone. Invalid variants fail with the image URL.
    /// A selected image gets a div, and a picture if a small source is provided.
    pub fn body_with_images(
        &self,
        select: impl FnMut(&str) -> Option<Image>,
    ) -> Result<crate::Markup, String> {
        crate::Markup::markdown_images(&self.body, select)
    }

    /// Every page of the folder that is generated (not a draft), in the folder's order: by `order`, then the pages
    /// without one, each group by URL (a folder's `index.md` comes before the pages in it). On a site with languages,
    /// the pages of this page's language, in the order of that language's files.
    pub fn pages(&self) -> &[MarkdownEntry] {
        &self.pages
    }

    /// The page before this one in [`MarkdownPage::pages`]: in the same language, `None` at the first.
    pub fn previous(&self) -> Option<&MarkdownEntry> {
        self.index.checked_sub(1).map(|i| &self.pages[i])
    }

    /// The page after this one in [`MarkdownPage::pages`]: in the same language, `None` at the last.
    pub fn next(&self) -> Option<&MarkdownEntry> {
        self.pages.get(self.index + 1)
    }
}

/// A folder the manifest declared, with the site's function, which renders a page to its HTML.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct MarkdownFolder {
    pub(crate) folder: Markdown<ErasedLabels>,
    /// The function is Hermet's standard page ([`page`]): the pages get the standard CSS
    pub(crate) standard: bool,
    pub(crate) render: Box<dyn Fn(&MarkdownPage) -> String>,
}

/// The standard page of a folder of Markdown, to give to `App::markdown`: the site writes no Rust for its pages.
///
/// ```ignore
/// .markdown(hermet::markdown!("content").at("/docs/"), hermet::markdown::page)
/// ```
///
/// Each page is put in the standard layout: the title and the description in `<head>`, a navigation from the folder's
/// pages that follows its subfolders, the content, and links to the pages before and after. Two files at the folder's
/// root change it, and both are optional:
///
/// - `style.css`: the CSS of the folder's pages. It applies to those pages alone, and its rules win over the standard
///   CSS and over the site's own CSS (the layers are ordered
///   `markdown-default, global, layout, components, pages, markdown`).
/// - `layout.html`: the HTML around the content, in place of the standard layout (and of the standard CSS). A whole
///   document with the values `{title}`, `{description}`, `{body}`, `{nav}`, `{pagination}` and `{hermet:head}`.
///   A `<style>` in it is the layout's own CSS, with its classes scoped as in a template of the site. It has no
///   `<script>`: JavaScript is a Client Island of the site (a file under `src/components/`), whose element the layout
///   can hold.
///
/// The order of the navigation is the order of the links to the pages before and after: at each level by `order`, then
/// the pages without one by URL, with a subfolder's pages under its own page.
pub fn page<L>(page: &MarkdownPage<L>) -> StandardPage {
    #[cfg(not(target_arch = "wasm32"))]
    return StandardPage {
        page: page.retyped(),
    };
    #[cfg(target_arch = "wasm32")]
    {
        let _ = page;
        StandardPage {}
    }
}

/// What [`page`] returns: a page of a folder of Markdown in the standard layout, or in the folder's `layout.html`.
pub struct StandardPage {
    #[cfg(not(target_arch = "wasm32"))]
    page: MarkdownPage,
}

impl crate::Islands for StandardPage {}
impl crate::DocumentTemplate for StandardPage {
    fn __markdown_standard() -> bool {
        true
    }
}
impl crate::Template for StandardPage {
    #[cfg(not(target_arch = "wasm32"))]
    fn __hermet_render(&self, out: &mut String) {
        use hermet_syntax::markdown_layout::{Piece, Value};
        let page = &self.page;
        // A MarkdownPage has it when its folder was given to App::markdown with this function
        let standard = page.standard.as_ref().expect("hermet::markdown::page is given to App::markdown as it is: .markdown(folder, hermet::markdown::page). A page function of the site's own puts the page in a template of the site");
        let value = |value: &Value| match value {
            Value::Title => page.title(),
            Value::Description => page.description().unwrap_or(""),
        };
        for piece in &standard.layout {
            match piece {
                Piece::Lit(text) => out.push_str(text),
                Piece::Text(v) => crate::TextValue::write_text(value(v), out),
                Piece::Attr(v) => crate::AttrValue::write_attr(value(v), out),
                Piece::Body => crate::TextValue::write_text(&page.body, out),
                Piece::BasePath => out.push_str(crate::__base_path()),
                Piece::Nav => standard.write_nav(&page.pages, page.index, out),
                Piece::Pagination => standard.write_pagination(&page.pages, page.index, out),
                Piece::Head => out.push_str(crate::head()),
                // A layout writes them on a site with languages only, where each page has its language
                Piece::Lang => out.push_str(page.language.map_or("", |language| language.tag)),
                Piece::Dir => out.push_str(page.language.map_or("", |language| language.dir)),
            }
        }
    }

    /// The Worker's build renders no page of a folder of Markdown
    #[cfg(target_arch = "wasm32")]
    fn __hermet_render(&self, _out: &mut String) {}
}

/// A folder, read: its pages, the CSS of its own as it goes in their `<head>` (the standard CSS and the folder's
/// `style.css`), the JS of its own (the `<script>` of its `layout.html`), and what the site should know without the
/// build stopping.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct FolderRead {
    pub(crate) pages: Vec<MarkdownPage>,
    pub(crate) css: Option<String>,
    pub(crate) script: Option<FolderScript>,
    pub(crate) warnings: Vec<String>,
}

/// The `<script>` of a folder's `layout.html` (Issue #350): its JS, and what it declares about when the JS is loaded
/// (`for`, `load`), read with the rules of a Client Island's `<script>`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FolderScript {
    pub(crate) body: String,
    pub(crate) loading: hermet_syntax::client::Loading,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use read::{read_with_cache, SiteScanCache};

#[cfg(all(test, not(target_arch = "wasm32")))]
use read::read;

#[cfg(not(target_arch = "wasm32"))]
mod read {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::ops::Range;
    use std::path::{Component, Path, PathBuf};

    use pulldown_cmark::{
        Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
    };

    use unicase::UniCase;

    use hermet_syntax::markdown_layout::Piece;

    use super::{Markdown, MarkdownEntry, MarkdownPage};

    /// What is read: CommonMark, tables and footnotes. Nothing else is turned on, so `~~a~~`, `- [ ]`, `$x$` and
    /// `{#id}` stay text.
    fn options() -> Options {
        Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES
    }

    /// The keys of the block at the top of a file.
    const KEYS: &str = "title, description, order, draft";

    /// Cached site template scan per site root (`src/**/*.html`, `src/global.css`, `src/components/`, and
    /// `src/modules/`), reused across Markdown folders within one static generation run.
    #[derive(Default)]
    pub(crate) struct SiteScanCache {
        roots: BTreeMap<PathBuf, SiteScan>,
        #[cfg(test)]
        scans: usize,
    }

    struct SiteScan {
        /// Lightweight CSS name records (empty `html`, `css`, and `inline_styles`) for `src/**/*.html`
        scoped: Vec<(String, hermet_syntax::css::Scoped)>,
        /// Contents of `src/global.css`, if present
        global: Option<String>,
        /// Client Island scripts from `src/components/**/*.html` and `src/modules/` presence
        scripts: hermet_syntax::client::Scripts,
    }

    impl SiteScanCache {
        #[cfg(test)]
        pub(super) fn scans(&self) -> usize {
            self.scans
        }

        fn get_or_scan(&mut self, root: &Path) -> &SiteScan {
            if !self.roots.contains_key(root) {
                let scan = scan_site(root);
                #[cfg(test)]
                {
                    self.scans += 1;
                }
                self.roots.insert(root.to_path_buf(), scan);
            }
            self.roots.get(root).expect("site scan inserted")
        }
    }

    /// Walks `src/` once, reads each `.html` file once, extracts scripts once per file, and builds both the
    /// lightweight CSS name records and the site's Client Island `Scripts`.
    fn scan_site(root: &Path) -> SiteScan {
        use hermet_syntax::css::Scoped;
        let src = root.join("src");
        let components = src.join("components");
        // A hidden entry (.gitkeep) is not a module, as for the build
        let has_modules = fs::read_dir(src.join("modules"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| !entry.file_name().to_string_lossy().starts_with('.'));
        let mut scripts = hermet_syntax::client::Scripts::new(has_modules);
        let mut files = Vec::new();
        site_html(&src, &mut files);
        files.sort();
        let mut scoped = Vec::new();
        for file in files {
            // A file the build could not read, or whose <script> it refused, stopped the build before this program ran
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let extracted = hermet_syntax::extract_scripts_mapped(&text);
            let rel = file
                .strip_prefix(&src)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            if let Ok(found) = hermet_syntax::css::scope_file(&rel, &extracted.html) {
                scoped.push((
                    rel,
                    Scoped {
                        html: String::new(),
                        css: String::new(),
                        classes: found.classes,
                        keyframes: found.keyframes,
                        inline_styles: Vec::new(),
                    },
                ));
            }
            if file.starts_with(&components) {
                let script_rel = file
                    .strip_prefix(root)
                    .unwrap_or(&file)
                    .to_string_lossy()
                    .replace('\\', "/");
                let name = file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                let _ = scripts.read(&script_rel, &name, &extracted);
            }
        }
        let global = fs::read_to_string(src.join("global.css")).ok();
        SiteScan {
            scoped,
            global,
            scripts,
        }
    }

    /// Convenience wrapper around [`read_with_cache`] using a fresh [`SiteScanCache`], for tests.
    #[cfg(test)]
    pub(super) fn read<Lc: super::LabelsSpec>(
        folder: &Markdown<Lc>,
        standard: bool,
        languages: Option<&[super::FolderLanguage]>,
    ) -> Result<super::FolderRead, String> {
        read_with_cache(folder, standard, languages, &mut SiteScanCache::default())
    }

    /// The generated pages of a folder, in the folder's order, reusing `cache` for site template scans across
    /// multiple Markdown folders under the same root. The error lists every problem of every file, each with the file
    /// (and the line, where there is one).
    pub(crate) fn read_with_cache<Lc: super::LabelsSpec>(
        folder: &Markdown<Lc>,
        standard: bool,
        languages: Option<&[super::FolderLanguage]>,
        cache: &mut SiteScanCache,
    ) -> Result<super::FolderRead, String> {
        let mut problems = Vec::new();
        let mut warnings = Vec::new();
        if let Err(why) = check_at(folder.at) {
            return Err(format!("{}: .at({:?}): {why}", folder.written, folder.at));
        }
        let dir = check_root(folder)?;
        // The files of each language: the folder itself on a site without languages, and a folder per language, named
        // with its tag, on a site with them
        let mut groups: Vec<Group> = Vec::new();
        match languages {
            None => {
                let mut files = Vec::new();
                list(dir, dir, folder.written, None, &mut files, &mut problems);
                files.sort();
                groups.push(Group {
                    language: None,
                    dir: dir.to_path_buf(),
                    shown: folder.written.to_string(),
                    files,
                    sources: Vec::new(),
                });
                if folder.all_languages {
                    warnings.push(format!("warning: {}: .require_all_languages() does nothing on a site without languages (App::locales): take it out", folder.written));
                }
            }
            Some(languages) => {
                language_folders(dir, folder.written, languages, &mut problems);
                for language in languages {
                    let sub = dir.join(language.tag);
                    let shown = format!("{}/{}", folder.written, language.tag);
                    let mut files = Vec::new();
                    // A language without a folder has no page: each page of another language is missing in it
                    if fs::symlink_metadata(&sub).is_ok_and(|meta| meta.is_dir()) {
                        list(
                            &sub,
                            &sub,
                            &shown,
                            Some(folder.written),
                            &mut files,
                            &mut problems,
                        );
                    }
                    files.sort();
                    groups.push(Group {
                        language: Some(*language),
                        dir: sub,
                        shown,
                        files,
                        sources: Vec::new(),
                    });
                }
            }
        }
        // The layout on a site with languages can write the language of each page
        let parse_layout = |rel: &str, text: &str| match languages {
            Some(_) => hermet_syntax::markdown_layout::parse_in_languages(rel, text),
            None => hermet_syntax::markdown_layout::parse(rel, text),
        };
        // The two files at the folder's root that are not Markdown
        let own_layout = match read_own(dir, "layout.html") {
            Ok(Some(bytes)) => match String::from_utf8(bytes) {
                Ok(text) => Some(text),
                Err(_) => {
                    problems.push(format!(
                        "{}/layout.html: the file is not UTF-8",
                        folder.written
                    ));
                    None
                }
            },
            Ok(None) => None,
            Err(e) => {
                problems.push(format!("{}/layout.html: cannot read: {e}", folder.written));
                None
            }
        };
        // The CSS of the layout's <style>, for the layer of layouts, and the layout as it was read, for its names
        let mut layout_css = String::new();
        let mut own_names = None;
        let (layout, layout_lang) = match (&own_layout, standard) {
            // The file's own classes are named from its path as the manifest writes it: two folders can each have a
            // class of one name
            (Some(text), true) => {
                match parse_layout(&format!("{}/layout.html", folder.written), text) {
                    Ok(layout) => {
                        layout_css = layout.css.clone();
                        let pieces = layout.pieces.clone();
                        let lang = layout.lang.clone();
                        own_names = Some(layout);
                        (pieces, lang)
                    }
                    Err(found) => {
                        problems.extend(found.into_iter().map(|e| {
                            at_line(&format!("{}/layout.html", folder.written), e.line, &e.msg)
                        }));
                        (Vec::new(), None)
                    }
                }
            }
            (Some(_), false) => {
                warnings.push(format!("warning: {0}/layout.html is not used: the pages of {0} are made by a page function of the site's own, which puts them in a template of the site. The file is read with hermet::markdown::page. Take the file out, or give hermet::markdown::page to App::markdown", folder.written));
                (Vec::new(), None)
            }
            (None, _) => standard_layout(languages.is_some()),
        };
        if !standard && folder.labels.has_labels() {
            warnings.push(format!("warning: {0}: .labels() is not used: the pages of {0} are made by a page function of the site's own, which puts them in a template of the site. It is read with hermet::markdown::page. Take .labels() out, or give hermet::markdown::page to App::markdown", folder.written));
        }
        let (css, style_keyframes) = folder_css(
            dir,
            folder.written,
            standard && own_layout.is_none(),
            &layout_css,
            &mut problems,
        );
        problems.extend(css_names(
            folder,
            own_names.as_ref(),
            style_keyframes,
            cache,
        ));
        let script = match own_names
            .as_ref()
            .map(|layout| layout_script(folder, layout, cache))
        {
            Some(Ok(script)) => script,
            Some(Err(problem)) => {
                problems.push(problem);
                None
            }
            None => None,
        };

        for group in &mut groups {
            // The URLs of a language with a prefix start with it: /ja/docs/setup/
            let prefix = group
                .language
                .and_then(|language| language.prefix)
                .map_or(String::new(), |prefix| format!("/{prefix}"));
            for rel in &group.files {
                let shown = format!("{}/{rel}", group.shown);
                match read_one(&group.dir, rel, folder.at, &prefix) {
                    Ok(source) => group.sources.push(source),
                    Err(found) => problems.extend(
                        found
                            .into_iter()
                            .map(|(line, why)| at_line(&shown, line, &why)),
                    ),
                }
            }
        }

        // On a site with languages, the URL of each file in each language that has it (by index in `Locale::ALL`), in
        // the order of the files: for the pages missing in a language and for MarkdownPage::url_in. Drafts are in none
        let count = languages.map_or(0, |languages| languages.len());
        let mut in_languages: BTreeMap<&str, Vec<Option<String>>> = BTreeMap::new();
        // A translation is the file at the same path in each language's folder. Two paths whose pages have one URL
        // without a language (en/setup.md and ja/setup/index.md) are refused: the redirect of that URL would take either
        let mut by_path: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
        let mut split = false;
        // The drafts of each language (by index in `Locale::ALL`, then file): a page missing as a draft is told as one
        let mut drafts_in: BTreeSet<(usize, &str)> = BTreeSet::new();
        for group in &groups {
            let Some(language) = group.language else {
                continue;
            };
            drafts_in.extend(
                group
                    .sources
                    .iter()
                    .filter(|s| s.draft)
                    .map(|s| (language.index, s.rel.as_str())),
            );
            for source in group.sources.iter().filter(|s| !s.draft) {
                in_languages
                    .entry(source.rel.as_str())
                    .or_insert_with(|| vec![None; count])[language.index] =
                    Some(source.url.clone());
                match by_path.get(source.path.as_str()) {
                    // (two files of one language for one URL are told below, with the folder of that language)
                    Some((tag, rel)) if *rel != source.rel && *tag != language.tag => {
                        split = true;
                        problems.push(format!(
                            "{0}/{tag}/{rel} and {0}/{1}/{2} are the page {3} in two languages, from two paths: a translation is the file at the same path in each language's folder. Name both {rel}, or both {2}",
                            folder.written, language.tag, source.rel, source.path
                        ));
                    }
                    Some(_) => {}
                    None => {
                        by_path.insert(&source.path, (language.tag, &source.rel));
                    }
                }
            }
        }

        // The pages of every language by URL, for a link by its path: its heading is checked in whichever language
        let urls: BTreeMap<&str, &Vec<String>> = groups
            .iter()
            .flat_map(|g| g.sources.iter())
            .filter(|s| !s.draft)
            .map(|s| (s.url.as_str(), &s.ids))
            .collect();
        let draft_urls: BTreeMap<&str, &str> = groups
            .iter()
            .flat_map(|g| g.sources.iter())
            .filter(|s| s.draft)
            .map(|s| (s.url.as_str(), s.rel.as_str()))
            .collect();
        let mut converted: Vec<Vec<(&Source, crate::TrustedHtml)>> = Vec::new();
        for group in &groups {
            // Two files for one URL (a.md and a/index.md)
            let mut by_url: BTreeMap<&str, &str> = BTreeMap::new();
            for source in group.sources.iter().filter(|s| !s.draft) {
                if let Some(other) = by_url.insert(&source.url, &source.rel) {
                    problems.push(format!(
                        "{0}/{other} and {0}/{1} are both the page {2}: rename one",
                        group.shown, source.rel, source.url
                    ));
                }
            }
            // The files of the other languages that this one has not: a relative link to one is refused, with its URL
            // (the first language in the site's order that has it: the later ones are put in first)
            let elsewhere: BTreeMap<&str, (&str, &str)> = groups
                .iter()
                .rev()
                .filter(|other| other.language != group.language)
                .flat_map(|other| {
                    other.sources.iter().filter(|s| !s.draft).map(move |s| {
                        (
                            s.rel.as_str(),
                            (other.language.map_or("", |l| l.tag), s.url.as_str()),
                        )
                    })
                })
                .collect();
            // With a prefix on every language, a path without one is the Gate's to send to a language (#381)
            let redirected: BTreeMap<&str, Vec<&str>> = match (languages, group.language) {
                (Some(languages), Some(language))
                    if languages.iter().any(|l| l.default && l.prefix.is_some()) =>
                {
                    by_path
                        .iter()
                        .filter_map(|(path, (_, rel))| {
                            let urls = in_languages.get(rel)?;
                            let first = urls[language.index].as_deref();
                            let rest = languages
                                .iter()
                                .filter(|l| l.index != language.index)
                                .filter_map(|l| urls[l.index].as_deref());
                            Some((*path, first.into_iter().chain(rest).collect()))
                        })
                        .collect()
                }
                _ => BTreeMap::new(),
            };
            let site = Site {
                pages: group
                    .sources
                    .iter()
                    .filter(|s| !s.draft)
                    .map(|s| (s.rel.as_str(), (s.url.as_str(), &s.ids)))
                    .collect(),
                urls: urls.clone(),
                drafts: group
                    .sources
                    .iter()
                    .filter(|s| s.draft)
                    .map(|s| s.rel.as_str())
                    .collect(),
                draft_urls: draft_urls.clone(),
                language: group.language.map(|l| l.tag),
                elsewhere,
                redirected,
            };
            let mut pages = Vec::new();
            for source in group.sources.iter().filter(|s| !s.draft) {
                let shown = format!("{}/{}", group.shown, source.rel);
                match convert(source, &site) {
                    Ok(html) => match crate::TrustedHtml::checked(html) {
                        Ok(body) => pages.push((source, body)),
                        // Hermet writes the HTML: a page that does not pass is Hermet's mistake, named with the file all the same
                        Err(why) => problems.push(format!("{shown}: the converted page does not pass the trusted HTML check: {why}")),
                    },
                    Err(found) => problems.extend(found.into_iter().map(|(line, why)| at_line(&shown, line, &why))),
                }
            }
            converted.push(pages);
        }
        // A page of one language that another has not: a 404 in that language, listed, or a stop when the folder asks
        // for every page in every language. Not told beside two paths for one page, which name the files to rename
        if let (Some(languages), false) = (languages, split) {
            for group in &groups {
                let Some(language) = group.language else {
                    continue;
                };
                let tag = language.tag;
                // Each with the languages that have it, and whether it is a draft in this one
                let missing: Vec<(&str, String, bool)> = in_languages
                    .iter()
                    .filter(|(_, urls)| urls[language.index].is_none())
                    .map(|(rel, urls)| {
                        (
                            *rel,
                            languages
                                .iter()
                                .filter(|l| urls[l.index].is_some())
                                .map(|l| l.tag)
                                .collect::<Vec<_>>()
                                .join(", "),
                            drafts_in.contains(&(language.index, *rel)),
                        )
                    })
                    .collect();
                if missing.is_empty() {
                } else if folder.all_languages {
                    problems.extend(missing.iter().map(|(rel, others, draft)| match draft {
                        true => format!("{}/{rel}: a draft (draft = true), published in {others}, and .require_all_languages() asks for each page in every language: publish it, or take the setting out", group.shown),
                        false => format!("{}/{rel}: missing (written in {others}), and .require_all_languages() asks for each page in every language: write it, or take the setting out", group.shown),
                    }));
                } else {
                    let listed: Vec<String> = missing
                        .iter()
                        .map(|(rel, others, draft)| match draft {
                            true => format!("{rel} (a draft, published in {others})"),
                            false => format!("{rel} (written in {others})"),
                        })
                        .collect();
                    warnings.push(format!("warning: {}: not in {tag}, and a 404 at its URL in {tag}: {}. Give .require_all_languages() to the folder to stop the build on a page missing in a language", group.shown, listed.join(", ")));
                }
            }
        }
        if !problems.is_empty() {
            return Err(format!(
                "{} problem(s) in the Markdown of {}:\n  {}",
                problems.len(),
                folder.written,
                problems.join("\n  ")
            ));
        }

        let layout_uses_page_lang = layout.contains(&Piece::Lang);
        let mut pages = Vec::new();
        for (group, mut converted) in groups.iter().zip(converted) {
            // The folder's order: by order, then the pages without one; each by URL, so a folder's own page (index.md)
            // comes before the pages in it
            converted.sort_by(|(a, _), (b, _)| {
                (a.order.is_none(), a.order, &a.url).cmp(&(b.order.is_none(), b.order, &b.url))
            });
            let folder_of = group
                .language
                .map_or(String::new(), |l| format!("{}/", l.tag));
            let entries: std::rc::Rc<[MarkdownEntry]> = converted
                .iter()
                .map(|(s, _)| MarkdownEntry {
                    url: s.url.clone(),
                    title: s.title.clone(),
                    description: s.description.clone(),
                    order: s.order,
                    source: format!("{folder_of}{}", s.rel),
                    source_hash: s.hash.clone(),
                })
                .collect();
            let prefix = group
                .language
                .and_then(|language| language.prefix)
                .map_or(String::new(), |prefix| format!("/{prefix}"));
            let page_lang = if layout_uses_page_lang {
                group.language.map(|l| l.tag.to_string())
            } else {
                layout_lang.clone()
            };
            let labels = folder.labels.labels_for(group.language.map(|l| l.index));
            let standard = standard.then(|| {
                std::rc::Rc::new(Standard::new(
                    layout.clone(),
                    &entries,
                    &format!("{prefix}{}", folder.at),
                    &folder_of,
                    labels,
                    page_lang,
                ))
            });
            for (index, (source, body)) in converted.into_iter().enumerate() {
                let urls: std::rc::Rc<[Option<String>]> =
                    in_languages.get(source.rel.as_str()).map_or_else(
                        || std::rc::Rc::from(Vec::new()),
                        |urls| std::rc::Rc::from(urls.clone()),
                    );
                pages.push(MarkdownPage {
                    pages: entries.clone(),
                    index,
                    body,
                    language: group.language,
                    urls,
                    path: source.path.clone(),
                    standard: standard.clone(),
                    _locale: std::marker::PhantomData,
                });
            }
        }
        Ok(super::FolderRead {
            pages,
            css,
            script,
            warnings,
        })
    }

    /// The files of one language (or of the folder, on a site without languages), read
    struct Group {
        language: Option<super::FolderLanguage>,
        dir: PathBuf,
        /// The folder as the messages name it: `content/docs/ja`
        shown: String,
        files: Vec<String>,
        sources: Vec<Source>,
    }

    /// On a site with languages, what is at the root of a folder of Markdown: a folder per language, named with its tag,
    /// and `layout.html` and `style.css` for all of them. A Markdown file there, and a folder that is no language of the
    /// site, are problems: an existing `ja/` of ordinary pages is never taken for the Japanese pages without a word.
    fn language_folders(
        dir: &Path,
        written: &str,
        languages: &[super::FolderLanguage],
        problems: &mut Vec<String>,
    ) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                return problems.push(format!("{written}: cannot read {}: {e}", dir.display()))
            }
        };
        let tags = languages
            .iter()
            .map(|l| format!("{}/", l.tag))
            .collect::<Vec<_>>()
            .join(", ");
        let default = languages
            .iter()
            .find(|l| l.default)
            .or(languages.first())
            .map_or("", |l| l.tag);
        let mut found: Vec<(String, std::io::Result<fs::FileType>)> = entries
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.file_type()))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, kind) in found {
            if name.starts_with('.') {
                continue;
            }
            let kind = match kind {
                Ok(kind) => kind,
                Err(e) => {
                    problems.push(format!("{written}/{name}: cannot read: {e}"));
                    continue;
                }
            };
            if kind.is_symlink() {
                problems.push(format!("{written}/{name}: symbolic links are not allowed. Put the Markdown files in the folder itself"));
            } else if kind.is_dir() {
                if languages.iter().any(|l| l.tag == name) {
                    continue;
                }
                match languages.iter().find(|l| l.tag.eq_ignore_ascii_case(&name)) {
                    Some(language) => problems.push(format!("{written}/{name}/: the folder of a language is named with its tag as the site declares it: rename it {written}/{}/", language.tag)),
                    None => problems.push(format!("{written}/{name}/: on a site with languages, a folder at the root of a folder of Markdown is the folder of one of its languages ({tags}), and {name} is not one. Move it into the folder of its language ({written}/{default}/{name}/)")),
                }
            } else if kind.is_file() {
                if name == "layout.html" || name == "style.css" {
                    continue;
                }
                if name.ends_with(".md") {
                    problems.push(format!("{written}/{name}: on a site with languages, the pages of a folder of Markdown are in a folder per language. Move the file into the folder of its language ({written}/{default}/{name})"));
                } else {
                    problems.push(not_markdown(written, &name));
                }
            } else {
                problems.push(format!("{written}/{name}: not a regular file"));
            }
        }
    }

    /// The problem of a file in a folder of Markdown that is not Markdown
    fn not_markdown(written: &str, rel: &str) -> String {
        format!("{written}/{rel}: only Markdown files (.md) are read in this folder, and nothing else in it is served. Put an image or another file in public/, and link to it with its path (/images/a.png)")
    }

    /// The standard layout: what a page of the standard page is put in when the folder has no `layout.html`.
    pub(super) const STANDARD_LAYOUT: &str = include_str!("markdown/layout.html");

    /// The standard CSS, for the pages in the standard layout.
    pub(super) const STANDARD_CSS: &str = include_str!("markdown/style.css");

    /// The standard layout. On a site with languages, its `<html>` has the language and the direction of each page.
    fn standard_layout(languages: bool) -> (Vec<Piece>, Option<String>) {
        let layout = if languages {
            hermet_syntax::markdown_layout::parse_in_languages(
                "hermet/markdown/layout.html",
                &STANDARD_LAYOUT.replacen(
                    "<html lang=\"en\">",
                    "<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">",
                    1,
                ),
            )
        } else {
            hermet_syntax::markdown_layout::parse("hermet/markdown/layout.html", STANDARD_LAYOUT)
        };
        let layout = layout.expect("Hermet's standard layout is a layout");
        (layout.pieces, layout.lang)
    }

    /// Whether a BCP 47 language tag has English (`en`) as its primary subtag.
    fn is_english(lang: &str) -> bool {
        lang.split('-')
            .next()
            .is_some_and(|primary| primary.eq_ignore_ascii_case("en"))
    }

    /// What the standard page of a folder is made with: the layout, and the folder's pages as `{nav}` shows them.
    #[derive(Debug)]
    pub(crate) struct Standard {
        pub(super) layout: Vec<Piece>,
        /// The entries at the top of `{nav}`
        nav: Vec<Node>,
        /// The pages in the order of `{nav}`, top to bottom: indexes into the folder's list
        order: Vec<usize>,
        /// Labels for `{nav}` and `{pagination}`
        labels: super::Labels,
        /// The page's `<html lang="...">` value, if any
        lang: Option<String>,
        /// The position of each page (by index into the folder's list) in `order`, for O(1) pagination lookup
        order_pos: Vec<Option<usize>>,
    }

    /// An entry of `{nav}`: a page, or a subfolder with the pages in it.
    #[derive(Debug, Default)]
    struct Node {
        /// Its URL: the page's, or the one a subfolder's own page would have
        url: String,
        /// The subfolder's name as it is on disk, for a subfolder without a page of its own
        name: String,
        /// The page, as an index into the folder's list. `None` for a subfolder without an `index.md`
        page: Option<usize>,
        children: Vec<Node>,
    }

    impl Standard {
        /// `at` is where the pages are served (with the prefix of their language), and `folder_of` the folder of their
        /// language at the start of their sources (`ja/`), or nothing.
        fn new(
            layout: Vec<Piece>,
            entries: &[MarkdownEntry],
            at: &str,
            folder_of: &str,
            labels: Option<super::Labels>,
            lang: Option<String>,
        ) -> Standard {
            let mut root = Node {
                url: at.to_string(),
                ..Node::default()
            };
            for (index, entry) in entries.iter().enumerate() {
                // content/guide/setup.md is the page /docs/guide/setup/: one name on disk for each part of the URL
                let source = entry
                    .source
                    .strip_prefix(folder_of)
                    .unwrap_or(&entry.source);
                let stem = source.strip_suffix(".md").unwrap_or(source);
                let names: Vec<&str> = stem.split('/').collect();
                let names = if names.last() == Some(&"index") {
                    &names[..names.len() - 1]
                } else {
                    &names[..]
                };
                let mut node = &mut root;
                for (name, part) in names.iter().zip(entry.url[at.len()..].split('/')) {
                    let url = format!("{}{part}/", node.url);
                    let found = match node.children.iter().position(|child| child.url == url) {
                        Some(found) => found,
                        None => {
                            node.children.push(Node {
                                url,
                                name: name.to_string(),
                                ..Node::default()
                            });
                            node.children.len() - 1
                        }
                    };
                    node = &mut node.children[found];
                }
                node.page = Some(index);
            }
            // At each level as the folder's list is ordered: by order, then the entries without one, each by URL. A
            // subfolder stands where its own page does; one without a page has no order
            fn sort(nodes: &mut [Node], entries: &[MarkdownEntry]) {
                nodes.sort_by(|a, b| {
                    let order = |node: &Node| node.page.and_then(|page| entries[page].order);
                    (order(a).is_none(), order(a), &a.url).cmp(&(
                        order(b).is_none(),
                        order(b),
                        &b.url,
                    ))
                });
                for node in nodes {
                    sort(&mut node.children, entries);
                }
            }
            sort(&mut root.children, entries);
            // The folder's own page (index.md at its root) is the first entry, beside the others
            let mut nav = Vec::new();
            if let Some(page) = root.page {
                nav.push(Node {
                    url: root.url.clone(),
                    page: Some(page),
                    ..Node::default()
                });
            }
            nav.append(&mut root.children);
            fn walk(nodes: &[Node], order: &mut Vec<usize>) {
                for node in nodes {
                    order.extend(node.page);
                    walk(&node.children, order);
                }
            }
            let mut order = Vec::new();
            walk(&nav, &mut order);
            let mut order_pos = vec![None; entries.len()];
            for (pos, &page) in order.iter().enumerate() {
                if let Some(slot) = order_pos.get_mut(page) {
                    slot.get_or_insert(pos);
                }
            }
            let labels = labels.unwrap_or(super::Labels::ENGLISH);
            Standard {
                layout,
                nav,
                order,
                order_pos,
                labels,
                lang,
            }
        }

        /// The page's language tag when it is known and not English, so a `<nav>` whose `aria-label` is still
        /// Hermet's English default can be tagged `lang="en"` and its descendants reset to the page language
        /// (WCAG 2.2 Technique H58).
        fn non_english_page_lang(&self) -> Option<&str> {
            self.lang.as_deref().filter(|lang| !is_english(lang))
        }

        /// Whether a `<span>` label (`Previous` or `Next`) still using Hermet's English default needs `lang="en"`:
        /// when the page is not known to be English.
        fn tag_pagination_span_en(&self, is_default: bool) -> bool {
            is_default && !self.lang.as_deref().is_some_and(is_english)
        }

        /// `{nav}`: the folder's pages as nested lists that follow its subfolders, with the page being read marked.
        /// The elements and the class name are fixed: a site's CSS relies on them.
        pub(super) fn write_nav(
            &self,
            entries: &[MarkdownEntry],
            current: usize,
            out: &mut String,
        ) {
            fn list(
                nodes: &[Node],
                entries: &[MarkdownEntry],
                current: usize,
                lang: Option<&str>,
                out: &mut String,
            ) {
                match lang {
                    Some(lang) => {
                        out.push_str("<ul lang=\"");
                        crate::AttrValue::write_attr(lang, out);
                        out.push_str("\">\n");
                    }
                    None => out.push_str("<ul>\n"),
                }
                for node in nodes {
                    out.push_str("<li>");
                    match node.page {
                        Some(page) => {
                            out.push_str("<a href=\"");
                            out.push_str(crate::__base_path());
                            crate::AttrValue::write_attr(entries[page].url.as_str(), out);
                            out.push_str(if page == current {
                                "\" aria-current=\"page\">"
                            } else {
                                "\">"
                            });
                            crate::TextValue::write_text(entries[page].title.as_str(), out);
                            out.push_str("</a>");
                        }
                        None => {
                            out.push_str("<span>");
                            crate::TextValue::write_text(node.name.as_str(), out);
                            out.push_str("</span>");
                        }
                    }
                    if !node.children.is_empty() {
                        out.push('\n');
                        list(&node.children, entries, current, None, out);
                    }
                    out.push_str("</li>\n");
                }
                out.push_str("</ul>\n");
            }
            let page_lang = self
                .labels
                .nav_default
                .then(|| self.non_english_page_lang())
                .flatten();
            out.push_str("<nav class=\"md-nav\"");
            if page_lang.is_some() {
                out.push_str(" lang=\"en\"");
            }
            out.push_str(" aria-label=\"");
            crate::AttrValue::write_attr(self.labels.nav, out);
            out.push_str("\">\n");
            list(&self.nav, entries, current, page_lang, out);
            out.push_str("</nav>");
        }

        /// `{pagination}`: the links to the pages before and after, in the order of `{nav}`. Nothing for a folder of
        /// one page. The elements and the class name are fixed, as those of `{nav}` are.
        pub(super) fn write_pagination(
            &self,
            entries: &[MarkdownEntry],
            current: usize,
            out: &mut String,
        ) {
            let Some(at) = self.order_pos.get(current).copied().flatten() else {
                return;
            };
            let previous = at.checked_sub(1).map(|i| self.order[i]);
            let next = self.order.get(at + 1).copied();
            if previous.is_none() && next.is_none() {
                return;
            }
            let page_lang = self
                .labels
                .pagination_default
                .then(|| self.non_english_page_lang())
                .flatten();
            out.push_str("<nav class=\"md-pagination\"");
            if page_lang.is_some() {
                out.push_str(" lang=\"en\"");
            }
            out.push_str(" aria-label=\"");
            crate::AttrValue::write_attr(self.labels.pagination, out);
            out.push_str("\">\n");
            for (page, rel, label, is_default) in [
                (
                    previous,
                    "prev",
                    self.labels.previous,
                    self.labels.previous_default,
                ),
                (next, "next", self.labels.next, self.labels.next_default),
            ] {
                let Some(page) = page else { continue };
                out.push_str("<a href=\"");
                out.push_str(crate::__base_path());
                crate::AttrValue::write_attr(entries[page].url.as_str(), out);
                out.push_str("\" rel=\"");
                out.push_str(rel);
                if let Some(lang) = page_lang {
                    out.push_str("\" lang=\"");
                    crate::AttrValue::write_attr(lang, out);
                }
                out.push_str(if self.tag_pagination_span_en(is_default) {
                    "\"><span lang=\"en\">"
                } else {
                    "\"><span>"
                });
                crate::TextValue::write_text(label, out);
                out.push_str("</span> ");
                crate::TextValue::write_text(entries[page].title.as_str(), out);
                out.push_str("</a>\n");
            }
            out.push_str("</nav>");
        }
    }

    /// The statement that orders the layers of a page of a folder: Hermet's standard CSS first, so anything of the
    /// site wins over it, and the folder's own CSS last, so it wins over the rest. It is the first CSS of the page;
    /// the site's own CSS names its four layers again, in the same order.
    pub(crate) const LAYERS: &str =
        "@layer markdown-default, global, layout, components, pages, markdown;\n";

    /// The CSS of the folder's pages: the standard CSS (`standard`: the pages are in the standard layout) and the
    /// folder's `style.css`, each in its layer, after the statement that orders the layers. `None` when there is
    /// neither: the pages then have the site's head.
    /// The names of a folder's CSS against the names of the CSS that is on the same pages, with the check the build
    /// makes for the site's own files ([`hermet_syntax::css::name_problems`]). The pages of the folder have the site's
    /// CSS too, so a second `@keyframes` of a name would change an animation of the site on them.
    ///
    /// - The `<style>` of the folder's `layout.html`: a class with the name of a class of `src/global.css`, and a
    ///   `@keyframes` name that `global.css` or a template of the site has.
    /// - The folder's `style.css`: a `@keyframes` name that `global.css`, a template of the site or the folder's own
    ///   `layout.html` has. Its classes are not checked: a class of `global.css` written there changes that class on
    ///   the folder's pages, which is what the file is for.
    ///
    /// Another folder of Markdown is not looked at: its CSS is on no page of this one, so the two can share a name.
    ///
    /// The site's names are read from its `src/`, as the build reads them: `global.css`, and the `<style>` of every
    /// `.html` file. The package's root is the folder's path without the folder as the manifest writes it
    /// (`hermet::markdown!` joins the two).
    fn site_root<Lc>(folder: &Markdown<Lc>) -> Option<&Path> {
        folder
            .dir
            .strip_suffix(folder.written)
            .map(|root| Path::new(root.trim_end_matches('/')))
    }

    fn css_names<Lc>(
        folder: &Markdown<Lc>,
        layout: Option<&hermet_syntax::markdown_layout::Layout>,
        style_keyframes: BTreeSet<String>,
        cache: &mut SiteScanCache,
    ) -> Vec<String> {
        use hermet_syntax::css::Scoped;
        let layout =
            layout.filter(|layout| !layout.classes.is_empty() || !layout.keyframes.is_empty());
        if layout.is_none() && style_keyframes.is_empty() {
            return Vec::new();
        }
        let Some(root) = site_root(folder) else {
            return vec![format!("{}: the names of the folder's CSS cannot be checked against the site's CSS: the site's src/ is not found from {}", folder.written, folder.dir)];
        };
        let scan = cache.get_or_scan(root);
        let mut scoped = scan.scoped.clone();
        // The folder's two files last, the layout before style.css: a name two files have is reported for the second
        let names = |classes: BTreeSet<String>, keyframes: BTreeSet<String>| Scoped {
            html: String::new(),
            css: String::new(),
            classes,
            keyframes,
            inline_styles: Vec::new(),
        };
        let own = [
            format!("{}/layout.html", folder.written),
            format!("{}/style.css", folder.written),
        ];
        if let Some(layout) = layout {
            scoped.push((
                own[0].clone(),
                names(layout.classes.clone(), layout.keyframes.clone()),
            ));
        }
        if !style_keyframes.is_empty() {
            scoped.push((own[1].clone(), names(BTreeSet::new(), style_keyframes)));
        }
        hermet_syntax::css::name_problems(&scoped, scan.global.as_deref())
            .into_iter()
            .filter(|problem| own.iter().any(|rel| problem.contains(rel.as_str())))
            .collect()
    }

    /// The `<script>` of the folder's `layout.html`, read as the `<script>` of a Client Island of the site is
    /// (`hermet_syntax::client`): one `<script>`, the check of its JS, a static `import` on a site with modules, and
    /// what `for` and `load` may say. `None` for a layout without one.
    ///
    /// The JS is on the folder's pages beside the site's own, so an element a `<script>` of the site names (`for`)
    /// cannot be named here. The site's are read from its `src/components/`, as the build reads them, and whether the
    /// site has modules from its `src/modules/` (the package's root is found as [`css_names`] finds it). Another
    /// folder of Markdown is not looked at: its JS is on no page of this one, so the two can name the same element.
    fn layout_script<Lc>(
        folder: &Markdown<Lc>,
        layout: &hermet_syntax::markdown_layout::Layout,
        cache: &mut SiteScanCache,
    ) -> Result<Option<super::FolderScript>, String> {
        if layout.scripts.scripts.is_empty() {
            return Ok(None);
        }
        let shown = format!("{}/layout.html", folder.written);
        let Some(root) = site_root(folder) else {
            return Err(format!("{shown}: the <script> cannot be read beside the site's Client Islands: the site's src/ is not found from {}", folder.dir));
        };
        let scan = cache.get_or_scan(root);
        match scan.scripts.read_beside(&layout.scripts) {
            Ok(read) => Ok(read.map(|(body, loading)| super::FolderScript {
                body: body.to_string(),
                loading,
            })),
            Err(problem) => {
                // The line of the <script>: the second one, when the problem is that there are two
                let line = layout
                    .script_lines
                    .get(usize::from(problem.code == "html.client_many_scripts"))
                    .or(layout.script_lines.first())
                    .copied()
                    .unwrap_or(0);
                Err(at_line(&shown, line, &problem.message))
            }
        }
    }

    /// The `.html` files under the site's `src/`.
    fn site_html(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                site_html(&path, out);
            } else if path.extension().is_some_and(|e| e == "html") {
                out.push(path);
            }
        }
    }

    /// One of the two files at the folder's root that are not Markdown (`layout.html`, `style.css`), or `None` when the
    /// folder has no such file. A symbolic link is not followed, as for a Markdown file: [`list`] has reported it, and
    /// what it names is not read.
    fn read_own(dir: &Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        let full = dir.join(name);
        match fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_file() => fs::read(&full).map(Some),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The CSS of the pages of a folder, and the names of the `@keyframes` of its `style.css` (for [`css_names`]).
    fn folder_css(
        dir: &Path,
        written: &str,
        standard: bool,
        layout: &str,
        problems: &mut Vec<String>,
    ) -> (Option<String>, BTreeSet<String>) {
        let mut keyframes = BTreeSet::new();
        let own = match read_own(dir, "style.css") {
            Ok(Some(bytes)) => match String::from_utf8(bytes) {
                Ok(text) => {
                    // A browser reads CRLF and a lone CR in a <style> as LF before it compares the hash
                    let text = text.replace("\r\n", "\n").replace('\r', "\n");
                    let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
                    match hermet_syntax::css::check_folder(&text) {
                        Ok(()) => {
                            keyframes = hermet_syntax::css::unchecked_keyframes(&text);
                            Some(hermet_syntax::css::minify(&text))
                        }
                        Err(why) => {
                            // "line 3: why" from the check, as file:3: why
                            let (line, why) = why
                                .strip_prefix("line ")
                                .and_then(|rest| rest.split_once(": "))
                                .and_then(|(n, why)| Some((n.parse().ok()?, why)))
                                .unwrap_or((0, why.as_str()));
                            problems.push(at_line(&format!("{written}/style.css"), line, why));
                            None
                        }
                    }
                }
                Err(_) => {
                    problems.push(format!("{written}/style.css: the file is not UTF-8"));
                    None
                }
            },
            Ok(None) => None,
            Err(e) => {
                problems.push(format!("{written}/style.css: cannot read: {e}"));
                None
            }
        };
        let own = own.filter(|own| !own.is_empty());
        let layout = hermet_syntax::css::minify(layout);
        if !standard && own.is_none() && layout.is_empty() {
            return (None, keyframes);
        }
        let mut css = String::from(LAYERS);
        if standard {
            css.push_str(&format!(
                "@layer markdown-default {{\n{}\n}}\n",
                hermet_syntax::css::minify(STANDARD_CSS)
            ));
        }
        // The <style> of the folder's layout.html, in the layer the <style> of a site's layout is in
        if !layout.is_empty() {
            css.push_str(&format!("@layer layout {{\n{layout}\n}}\n"));
        }
        if let Some(own) = own {
            css.push_str(&format!("@layer markdown {{\n{own}\n}}\n"));
        }
        (Some(css), keyframes)
    }

    fn at_line(file: &str, line: usize, why: &str) -> String {
        if line == 0 {
            format!("{file}: {why}")
        } else {
            format!("{file}:{line}: {why}")
        }
    }

    fn check_at(at: &str) -> Result<(), String> {
        if !at.starts_with('/') || !at.ends_with('/') {
            return Err("it starts and ends with /".into());
        }
        if at.contains("//") || !at.bytes().all(url_byte) {
            return Err("it holds letters and digits, -._~ and single / only".into());
        }
        Ok(())
    }

    /// A byte a generated URL may hold (`hermet::write_prerendered`'s rule)
    fn url_byte(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b"-._~/".contains(&b)
    }

    /// Checks the root Markdown folder and any intermediate directory components written in `folder.written` without
    /// following symbolic links.
    fn check_root<Lc>(folder: &Markdown<Lc>) -> Result<&Path, String> {
        let dir_trimmed = folder.dir.trim_end_matches(std::path::is_separator);
        let dir = Path::new(if dir_trimmed.is_empty() {
            folder.dir
        } else {
            dir_trimmed
        });
        let written_trimmed = folder.written.trim_end_matches(std::path::is_separator);
        if !written_trimmed.is_empty() {
            if let Some(prefix) = dir_trimmed.strip_suffix(written_trimmed) {
                if prefix.ends_with(std::path::is_separator) {
                    let mut cur = PathBuf::from(prefix);
                    let mut shown = String::new();
                    for comp in Path::new(written_trimmed).components() {
                        match comp {
                            Component::Normal(part) => {
                                cur.push(part);
                                if !shown.is_empty() {
                                    shown.push('/');
                                }
                                shown.push_str(&part.to_string_lossy());
                                check_dir_not_symlink(&cur, &shown, folder)?;
                            }
                            Component::CurDir => {}
                            _ => cur.push(comp.as_os_str()),
                        }
                    }
                }
            }
        }
        check_dir_not_symlink(dir, folder.written, folder)?;
        Ok(dir)
    }

    fn check_dir_not_symlink<Lc>(
        path: &Path,
        shown: &str,
        folder: &Markdown<Lc>,
    ) -> Result<(), String> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(format!("{}: the folder of Markdown is not there (the path is from the package's root: {})", folder.written, folder.dir))
            }
            Err(e) => Err(format!("{}: cannot read {}: {e}", folder.written, path.display())),
            Ok(m) if m.file_type().is_symlink() => {
                Err(format!("{shown}: symbolic links are not allowed. Put the Markdown files in the folder itself"))
            }
            Ok(m) if !m.is_dir() => {
                Err(format!("{shown}: not a directory (the path is from the package's root: {})", folder.dir))
            }
            Ok(_) => Ok(()),
        }
    }

    /// A source path consists of ordinary file names separated by the slashes produced by `list`.
    pub(super) fn valid_source_path(rel: &str) -> bool {
        rel.bytes().all(url_byte) && rel.split('/').all(|part| !matches!(part, "" | "." | ".."))
    }

    /// The Markdown files under `dir`, as paths from `base` with `/`. A file of another kind is a problem: nothing
    /// serves it from here. Names that start with `.` are passed over. Symbolic links and non-regular files are
    /// rejected without following links. `root` is the folder of Markdown when `base` is the folder of one of its
    /// languages, whose `layout.html` and `style.css` are at the root of all of them.
    fn list(
        base: &Path,
        dir: &Path,
        written: &str,
        root: Option<&str>,
        out: &mut Vec<String>,
        problems: &mut Vec<String>,
    ) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                return problems.push(format!("{written}: cannot read {}: {e}", dir.display()))
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    problems.push(format!("{written}: cannot read {}: {e}", dir.display()));
                    continue;
                }
            };
            let path = entry.path();
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            let Ok(relative) = path.strip_prefix(base) else {
                problems.push(format!(
                    "{written}: {} is outside the Markdown folder",
                    path.display()
                ));
                continue;
            };
            let Some(name) = relative.to_str() else {
                problems.push(format!(
                    "{written}/{}: not a UTF-8 path",
                    relative.display()
                ));
                continue;
            };
            // On Unix a backslash is part of a name. Only translate the platform's directory separator.
            let rel = name.replace(std::path::MAIN_SEPARATOR, "/");
            // DirEntry::file_type does not follow symbolic links
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(e) => {
                    problems.push(format!("{written}/{rel}: cannot read: {e}"));
                    continue;
                }
            };
            if kind.is_symlink() {
                problems.push(format!("{written}/{rel}: symbolic links are not allowed. Put the Markdown files in the folder itself"));
            } else if kind.is_dir() {
                list(base, &path, written, root, out, problems);
            } else if kind.is_file() {
                if rel.ends_with(".md") {
                    out.push(rel);
                } else if root.is_none() && (rel == "layout.html" || rel == "style.css") {
                    // The two files at the folder's root that are not Markdown: read by `read`
                } else if rel == "layout.html"
                    || rel == "style.css"
                    || rel.ends_with("/layout.html")
                    || rel.ends_with("/style.css")
                {
                    let name = rel.rsplit('/').next().unwrap_or(&rel);
                    match root {
                        Some(root) => problems.push(format!("{written}/{rel}: layout.html and style.css are read at the folder's root only ({root}/{name}), for the pages of all its languages")),
                        None => problems.push(format!("{written}/{rel}: layout.html and style.css are read at the folder's root only ({written}/{name}), for all the pages of the folder")),
                    }
                } else {
                    problems.push(not_markdown(written, &rel));
                }
            } else {
                problems.push(format!("{written}/{rel}: not a regular file"));
            }
        }
    }

    /// A file, read: its page information, its URL, and the ids of its headings.
    struct Source {
        rel: String,
        url: String,
        /// The URL without the prefix of its language: `/docs/setup/` for `/ja/docs/setup/`
        path: String,
        title: String,
        description: Option<String>,
        order: Option<i64>,
        draft: bool,
        hash: String,
        /// The text after the block at the top, with `\n` line ends
        body: String,
        /// The lines before `body` (the block at the top)
        lines_before: usize,
        /// The ids of the headings, in order (without the `c-` prefix)
        ids: Vec<String>,
        /// Parsed Markdown events and byte ranges for non-draft files (empty for drafts)
        events: Vec<(Event<'static>, Range<usize>)>,
    }

    type Problems = Vec<(usize, String)>;

    /// `prefix` is the prefix of the file's language (`/ja`), or nothing.
    fn read_one(dir: &Path, rel: &str, at: &str, prefix: &str) -> Result<Source, Problems> {
        // Only the relative path of a page is joined to the folder. Links in the text have their own rules.
        if !valid_source_path(rel) {
            return Err(vec![(
                0,
                "rename the file or folder using only ASCII letters, digits and -._~".to_string(),
            )]);
        }
        let full = dir.join(rel);
        let meta =
            fs::symlink_metadata(&full).map_err(|e| vec![(0, format!("cannot read: {e}"))])?;
        if meta.file_type().is_symlink() {
            return Err(vec![(
                0,
                "symbolic links are not allowed. Put the Markdown files in the folder itself"
                    .to_string(),
            )]);
        }
        if !meta.file_type().is_file() {
            return Err(vec![(0, "not a regular file".to_string())]);
        }
        let bytes = fs::read(&full).map_err(|e| vec![(0, format!("cannot read: {e}"))])?;
        let hash = hermet_syntax::hex(&hermet_syntax::sha256(&bytes));
        let text = String::from_utf8(bytes)
            .map_err(|_| vec![(0, "the file is not UTF-8".to_string())])?
            .replace("\r\n", "\n");
        // A UTF-8 signature precedes both front matter and Markdown. Keep hashing the original bytes.
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let stem = rel.strip_suffix(".md").unwrap_or(rel);
        let path = match stem.strip_suffix("index") {
            Some(folder) if folder.is_empty() || folder.ends_with('/') => folder.to_string(),
            _ => format!("{stem}/"),
        };
        let bare = format!("{at}{path}");
        let url = format!("{prefix}{bare}");
        let mut problems = Vec::new();
        let (front, body, lines_before) = split_front(text).map_err(|why| vec![(1, why)])?;
        let info = match front {
            Some(front) => page_info(front),
            None => Ok(Info::default()),
        };
        let info = info.map_err(|found| {
            problems.extend(found);
            std::mem::take(&mut problems)
        })?;
        let (ids, first_h1, events) = parse_body(body, !info.draft);
        let title = match info.title.or(first_h1) {
            Some(title) => title,
            // A draft is not generated: nothing of it is asked but its block at the top
            None if info.draft => String::new(),
            None => {
                problems.push((1, "the page has no title: write title = \"…\" in a block at the top of the file (between two lines of +++), or start the text with a heading (# Title)".to_string()));
                String::new()
            }
        };
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Source {
            rel: rel.to_string(),
            url,
            path: bare,
            title,
            description: info.description,
            order: info.order,
            draft: info.draft,
            hash,
            body: body.to_string(),
            lines_before,
            ids,
            events,
        })
    }

    /// The block at the top (between a first line `+++` and the next line `+++`), the text after it, and how many
    /// lines are before that text.
    fn split_front(text: &str) -> Result<(Option<&str>, &str, usize), String> {
        let Some(rest) = text.strip_prefix("+++\n") else {
            return Ok((None, text, 0));
        };
        let mut at = 0;
        for line in rest.split_inclusive('\n') {
            if line.trim_end_matches('\n') == "+++" {
                let front = &rest[..at];
                let body = &rest[at + line.len()..];
                return Ok((Some(front), body, front.matches('\n').count() + 2));
            }
            at += line.len();
        }
        Err("the block of page information that starts with +++ on the first line has no closing +++ line".to_string())
    }

    #[derive(Default)]
    struct Info {
        title: Option<String>,
        description: Option<String>,
        order: Option<i64>,
        draft: bool,
    }

    /// The page information, from the block at the top (TOML). The lines are the file's (the block starts on line 2).
    fn page_info(front: &str) -> Result<Info, Problems> {
        let table: toml::Table = toml::from_str(front).map_err(|e| {
            let line = e.span().map_or(1, |span| {
                2 + front[..span.start.min(front.len())].matches('\n').count()
            });
            vec![(
                line,
                format!("the block at the top is not TOML: {}", e.message()),
            )]
        })?;
        let line_of = |key: &str| {
            front
                .lines()
                .position(|line| {
                    line.trim_start()
                        .strip_prefix(key)
                        .is_some_and(|rest| rest.trim_start().starts_with('='))
                })
                .map_or(1, |i| i + 2)
        };
        let mut info = Info::default();
        let mut problems = Vec::new();
        for (key, value) in &table {
            let line = line_of(key);
            match (key.as_str(), value) {
                ("title", toml::Value::String(s)) if s.trim().is_empty() => {
                    problems.push((line, "title is empty".to_string()))
                }
                ("title", toml::Value::String(s)) => info.title = Some(s.clone()),
                ("description", toml::Value::String(s)) => info.description = Some(s.clone()),
                ("order", toml::Value::Integer(n)) => info.order = Some(*n),
                ("draft", toml::Value::Boolean(b)) => info.draft = *b,
                ("title" | "description", other) => problems.push((
                    line,
                    format!("{key} is text in quotes, not {}", other.type_str()),
                )),
                ("order", other) => problems.push((
                    line,
                    format!("order is a whole number, not {}", other.type_str()),
                )),
                ("draft", other) => problems.push((
                    line,
                    format!("draft is true or false, not {}", other.type_str()),
                )),
                _ => problems.push((line, format!("{key} is not read here: the keys are {KEYS}"))),
            }
        }
        if problems.is_empty() {
            Ok(info)
        } else {
            problems.sort_by_key(|(line, _)| *line);
            Err(problems)
        }
    }

    /// Parses the Markdown body once: returns the ids of the headings in order, the text of the first `#` heading,
    /// and (when `keep_events` is true) the owned event stream with byte ranges for [`convert`].
    pub(super) fn parse_body(
        body: &str,
        keep_events: bool,
    ) -> (
        Vec<String>,
        Option<String>,
        Vec<(Event<'static>, Range<usize>)>,
    ) {
        let mut ids = Vec::new();
        let mut used = BTreeSet::new();
        let mut first_h1 = None;
        let mut text: Option<(HeadingLevel, String)> = None;
        let mut events = Vec::new();
        for (event, range) in Parser::new_ext(body, options()).into_offset_iter() {
            match &event {
                Event::Start(Tag::Heading { level, .. }) => text = Some((*level, String::new())),
                Event::Text(t) | Event::Code(t) => {
                    if let Some((_, s)) = text.as_mut() {
                        s.push_str(t);
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some((_, s)) = text.as_mut() {
                        s.push(' ');
                    }
                }
                Event::End(TagEnd::Heading(_)) => {
                    if let Some((level, s)) = text.take() {
                        ids.push(unique(slug(&s), &mut used));
                        if level == HeadingLevel::H1 && first_h1.is_none() && !s.trim().is_empty() {
                            first_h1 = Some(s.trim().to_string());
                        }
                    }
                }
                _ => {}
            }
            if keep_events {
                events.push((event.into_static(), range));
            }
        }
        (ids, first_h1, events)
    }

    /// The id of a heading, from its text: lowercase; a space is `-`; ASCII punctuation other than `-` and `_` is left
    /// out, and so are the characters an id cannot hold (control characters, those that change the direction of text).
    /// Everything else is kept, in any script: `## 見出し 一` is `見出し-一`, `## Step 2: Build` is `step-2-build`.
    pub(super) fn slug(text: &str) -> String {
        let direction = |c: char| matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        let mut out = String::new();
        for c in text.trim().chars().flat_map(char::to_lowercase) {
            if c.is_whitespace() {
                out.push('-');
            } else if (c.is_ascii_punctuation() && c != '-' && c != '_')
                || c.is_control()
                || direction(c)
            {
                continue;
            } else {
                out.push(c);
            }
        }
        if out.is_empty() {
            "section".to_string()
        } else {
            out
        }
    }

    /// `id`, or `id-1`, `id-2`… when a heading before it has it.
    fn unique(id: String, used: &mut BTreeSet<String>) -> String {
        let mut candidate = id.clone();
        let mut n = 0;
        while used.contains(&candidate) {
            n += 1;
            candidate = format!("{id}-{n}");
        }
        used.insert(candidate.clone());
        candidate
    }

    /// The other pages of the folder, for the links.
    struct Site<'a> {
        /// By file: the URL and the ids
        pages: BTreeMap<&'a str, (&'a str, &'a Vec<String>)>,
        /// By URL: the ids
        urls: BTreeMap<&'a str, &'a Vec<String>>,
        drafts: BTreeSet<&'a str>,
        /// The URL a draft would have, with its file: a link to it by its path leads nowhere too
        draft_urls: BTreeMap<&'a str, &'a str>,
        /// The tag of the pages' language, on a site with languages
        language: Option<&'a str>,
        /// By file: a page of another language that this one has not, with that language's tag and the page's URL
        elsewhere: BTreeMap<&'a str, (&'a str, &'a str)>,
        /// On a site with a prefix on every language, the paths without a language that the Gate redirects to a page
        /// of the folder in a language chosen for the visitor (`/docs/setup/`), each with the page's URLs in the
        /// languages that have it: this one's first, then in the site's order
        redirected: BTreeMap<&'a str, Vec<&'a str>>,
    }

    /// One page, as HTML that passes the trusted HTML check.
    fn convert(source: &Source, site: &Site) -> Result<String, Problems> {
        let mut problems = Problems::new();
        // Where each line starts, for the line of an event
        let starts: Vec<usize> = std::iter::once(0)
            .chain(source.body.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let line_of =
            |offset: usize| source.lines_before + starts.partition_point(|&s| s <= offset);
        let mut w = Writer {
            out: vec![String::new()],
            ..Writer::default()
        };
        let mut headings = source.ids.iter();
        let mut in_html_block = false;
        for (event, range) in &source.events {
            let line = line_of(range.start);
            // The parser can also produce controls from character references. Check decoded text
            // before escaping it, while the source position is still available.
            let value = match event {
                Event::Text(value) | Event::Code(value) => Some(value),
                Event::Start(Tag::Link { title, .. } | Tag::Image { title, .. }) => Some(title),
                _ => None,
            };
            if let Some(value) = value {
                for (offset, part) in value.split('\n').enumerate() {
                    if let Some(c) = part.chars().find(|c| c.is_control() && *c != '\t') {
                        problems.push((
                            line + offset,
                            format!(
                                "remove the control character U+{:04X} from the Markdown",
                                c as u32
                            ),
                        ));
                    }
                }
            }
            if in_html_block {
                if let Event::End(TagEnd::HtmlBlock) = event {
                    in_html_block = false;
                }
                continue;
            }
            match event {
                Event::Start(tag) => match tag {
                    Tag::Paragraph => w.push("<p>"),
                    Tag::Heading { level, .. } => {
                        let id = headings.next().cloned().unwrap_or_default();
                        w.push(&format!("<{level} id=\"c-{id}\">"));
                    }
                    Tag::BlockQuote(_) => w.push("<blockquote>\n"),
                    Tag::CodeBlock(CodeBlockKind::Indented) => w.push("<pre tabindex=\"0\"><code>"),
                    Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                        match info.split_whitespace().next() {
                            None => w.push("<pre tabindex=\"0\"><code>"),
                            Some(lang)
                                if !lang.is_empty()
                                    && lang.bytes().all(|b| {
                                        b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
                                    }) =>
                            {
                                w.push(&format!(
                                    "<pre tabindex=\"0\"><code class=\"language-{lang}\">"
                                ))
                            }
                            Some(lang) => {
                                problems.push((line, format!("the language of a code block is letters, digits, - and _ (it becomes the class language-…): {lang}")));
                                w.push("<pre tabindex=\"0\"><code>");
                            }
                        }
                    }
                    Tag::HtmlBlock => {
                        in_html_block = true;
                        problems.push((line, html_refused(&source.body[range.clone()])));
                    }
                    Tag::List(Some(1)) => w.push("<ol>\n"),
                    Tag::List(Some(start)) if *start <= 9999 => {
                        w.push(&format!("<ol start=\"{start}\">\n"))
                    }
                    Tag::List(Some(start)) => {
                        problems.push((
                            line,
                            format!("a numbered list starts at 9999 at most: {start}"),
                        ));
                        w.push("<ol>\n");
                    }
                    Tag::List(None) => w.push("<ul>\n"),
                    Tag::Item => w.push("<li>"),
                    Tag::FootnoteDefinition(label) => {
                        w.out.push(String::new());
                        w.defining = Some((label.to_string(), line));
                    }
                    Tag::Table(alignments) => {
                        w.alignments = alignments.clone();
                        w.body_open = false;
                        w.table_headers.clear();
                        w.out.push(String::new());
                        w.table_head_buffered = true;
                    }
                    Tag::TableHead => {
                        w.in_head = true;
                        w.column = 0;
                        w.push("<thead>\n<tr>");
                    }
                    Tag::TableRow => {
                        if !w.body_open {
                            w.body_open = true;
                            w.push("<tbody>\n");
                        }
                        w.column = 0;
                        w.push("<tr>");
                    }
                    Tag::TableCell => {
                        if w.in_head {
                            w.table_headers.push(String::new());
                        }
                        let class = match w.alignments.get(w.column) {
                            Some(Alignment::Left) => " class=\"align-left\"",
                            Some(Alignment::Center) => " class=\"align-center\"",
                            Some(Alignment::Right) => " class=\"align-right\"",
                            _ => "",
                        };
                        let cell = if w.in_head {
                            format!("<th scope=\"col\"{class}>")
                        } else {
                            format!("<td{class}>")
                        };
                        w.push(&cell);
                    }
                    Tag::Emphasis => w.push("<em>"),
                    Tag::Strong => w.push("<strong>"),
                    // A link in the text of an image is text of its alt, as CommonMark has it: it leads nowhere
                    Tag::Link { .. } if w.image.is_some() => {}
                    Tag::Link {
                        dest_url, title, ..
                    } => {
                        let href = match link(dest_url, source, site) {
                            Ok(href) => href,
                            Err(why) => {
                                problems.push((line, why));
                                String::new()
                            }
                        };
                        let mut tag = format!("<a href=\"{href}\"");
                        if !title.is_empty() {
                            tag.push_str(" title=\"");
                            crate::escape_attr(title, &mut tag);
                            tag.push('"');
                        }
                        tag.push('>');
                        w.push(&tag);
                    }
                    // An image in the text of an image: its text is part of the outer image's alt, as CommonMark has it,
                    // and its file is not shown
                    Tag::Image { .. } if w.image.is_some() => w.inner_images += 1,
                    Tag::Image {
                        dest_url, title, ..
                    } => {
                        let src = url_attribute(dest_url);
                        let src = if dest_url.starts_with('/')
                            && hermet_syntax::trusted_href_ok(&src)
                        {
                            src
                        } else {
                            problems.push((line, format!("an image is a file of the site, written with its path from the root (a file in public/: /images/a.png), and this one is not: {dest_url}")));
                            String::new()
                        };
                        w.image = Some((src, title.to_string(), String::new()));
                    }
                    other => problems.push((line, format!("{other:?} is not read here"))),
                },
                Event::End(end) => match end {
                    TagEnd::Paragraph => w.push("</p>\n"),
                    TagEnd::Heading(level) => w.push(&format!("</{level}>\n")),
                    TagEnd::BlockQuote(_) => w.push("</blockquote>\n"),
                    TagEnd::CodeBlock => w.push("</code></pre>\n"),
                    TagEnd::List(true) => w.push("</ol>\n"),
                    TagEnd::List(false) => w.push("</ul>\n"),
                    TagEnd::Item => w.push("</li>\n"),
                    TagEnd::FootnoteDefinition => {
                        let html = w.out.pop().unwrap_or_default();
                        if let Some((label, line)) = w.defining.take() {
                            // The same case-insensitive comparison as the parser. A second definition is
                            // reported with its own spelling and the line of the first.
                            let key = UniCase::new(label);
                            if let Some((_, first)) = w.definitions.get(&key) {
                                problems.push((line, format!("the footnote [^{key}] is defined twice (first on line {first})")));
                            } else {
                                w.definitions.insert(key, (html, line));
                            }
                        }
                    }
                    TagEnd::Table => {
                        if w.table_head_buffered {
                            let buffered = w.out.pop().unwrap_or_default();
                            w.table_head_buffered = false;
                            w.push("<div class=\"md-table\" role=\"region\" aria-label=\"Table\" tabindex=\"0\"><table>\n");
                            w.push(&buffered);
                        }
                        if w.body_open {
                            w.push("</tbody>\n");
                        }
                        w.push("</table></div>\n");
                    }
                    TagEnd::TableHead => {
                        w.in_head = false;
                        w.push("</tr>\n</thead>\n");
                        if w.table_head_buffered {
                            let thead = w.out.pop().unwrap_or_default();
                            w.table_head_buffered = false;
                            let label = table_region_label(&w.table_headers);
                            let mut open = String::from(
                                "<div class=\"md-table\" role=\"region\" aria-label=\"",
                            );
                            crate::escape_attr(&label, &mut open);
                            open.push_str("\" tabindex=\"0\"><table>\n");
                            w.push(&open);
                            w.push(&thead);
                        }
                    }
                    TagEnd::TableRow => w.push("</tr>\n"),
                    TagEnd::TableCell => {
                        w.column += 1;
                        w.push(if w.in_head { "</th>" } else { "</td>" });
                    }
                    TagEnd::Emphasis => w.push("</em>"),
                    TagEnd::Strong => w.push("</strong>"),
                    TagEnd::Link => w.push("</a>"),
                    TagEnd::Image if w.inner_images > 0 => w.inner_images -= 1,
                    TagEnd::Image => {
                        if let Some((src, title, alt)) = w.image.take() {
                            let mut tag = format!("<img src=\"{src}\" alt=\"");
                            crate::escape_attr(&alt, &mut tag);
                            tag.push('"');
                            if !title.is_empty() {
                                tag.push_str(" title=\"");
                                crate::escape_attr(&title, &mut tag);
                                tag.push('"');
                            }
                            tag.push('>');
                            w.push(&tag);
                        }
                    }
                    _ => {}
                },
                Event::Text(text) => w.text(text),
                Event::Code(code) => {
                    if w.in_head {
                        if let Some(cell) = w.table_headers.last_mut() {
                            cell.push_str(&code);
                        }
                    }
                    if let Some((_, _, alt)) = w.image.as_mut() {
                        alt.push_str(code);
                    } else {
                        let mut html = String::from("<code>");
                        crate::escape_text(code, &mut html);
                        html.push_str("</code>");
                        w.push(&html);
                    }
                }
                Event::Html(html) | Event::InlineHtml(html) => {
                    problems.push((line, html_refused(html)))
                }
                Event::FootnoteReference(label) => {
                    let next = w.numbers.len() + 1;
                    let n = *w
                        .numbers
                        .entry(UniCase::new(label.to_string()))
                        .or_insert(next);
                    let count = w.references.entry(n).or_insert(0);
                    *count += 1;
                    let id = if *count == 1 {
                        format!("c-fnref:{n}")
                    } else {
                        format!("c-fnref:{n}-{count}")
                    };
                    w.push(&format!(
                        "<sup id=\"{id}\"><a href=\"#c-fn:{n}\" role=\"doc-noteref\">{n}</a></sup>"
                    ));
                }
                Event::SoftBreak => w.text("\n"),
                Event::HardBreak => w.push("<br>\n"),
                Event::Rule => w.push("<hr>\n"),
                other => problems.push((line, format!("{other:?} is not read here"))),
            }
        }
        let mut html = w.out.swap_remove(0);
        // The notes, in the order of their first reference, each with a link back to it
        let mut numbered: Vec<(&UniCase<String>, &usize)> = w.numbers.iter().collect();
        numbered.sort_by_key(|(_, n)| **n);
        if !numbered.is_empty() {
            html.push_str("<section class=\"footnotes\" role=\"doc-endnotes\" aria-labelledby=\"c-fn:label\">\n<div id=\"c-fn:label\" role=\"region\" lang=\"en\" aria-label=\"Footnotes\" aria-hidden=\"true\"></div>\n<ol>\n");
            for (label, n) in numbered {
                let back = format!("<a href=\"#c-fnref:{n}\" role=\"doc-backlink\" lang=\"en\" aria-label=\"Back to reference {n}\"><span aria-hidden=\"true\">\u{21a9}\u{fe0e}</span></a>");
                let note = match w.definitions.remove(label) {
                    Some((note, _)) => note,
                    None => {
                        problems.push((
                            0,
                            format!("the footnote [^{label}] is referenced and not written"),
                        ));
                        String::new()
                    }
                };
                let note = match note.trim_end().strip_suffix("</p>") {
                    Some(start) => format!("{start} {back}</p>\n"),
                    None => format!("{note}<p>{back}</p>\n"),
                };
                html.push_str(&format!("<li id=\"c-fn:{n}\">\n{note}</li>\n"));
            }
            html.push_str("</ol>\n</section>\n");
        }
        for (label, (_, line)) in &w.definitions {
            problems.push((
                *line,
                format!("the footnote [^{label}] is written and never referenced"),
            ));
        }
        if problems.is_empty() {
            Ok(html)
        } else {
            problems.sort_by_key(|(line, _)| *line);
            Err(problems)
        }
    }

    fn html_refused(html: &str) -> String {
        let first: String = html.trim().chars().take(40).collect();
        format!("HTML in Markdown is not read ({first}…): write it in Markdown. A page that needs HTML is a page of the site's own (src/pages/)")
    }

    #[derive(Default)]
    struct Writer {
        /// What is written, with the footnote being written on top
        out: Vec<String>,
        /// The footnote being written: its label and its line
        defining: Option<(String, usize)>,
        /// Each footnote written: its HTML and its line
        definitions: BTreeMap<UniCase<String>, (String, usize)>,
        /// The number of each footnote referenced, in the order of the first reference
        numbers: BTreeMap<UniCase<String>, usize>,
        /// How many references each number has had
        references: BTreeMap<usize, usize>,
        /// The image being read: its src, its title and its text
        image: Option<(String, String, String)>,
        /// How many images are open inside the image being read
        inner_images: usize,
        alignments: Vec<Alignment>,
        column: usize,
        in_head: bool,
        body_open: bool,
        table_head_buffered: bool,
        table_headers: Vec<String>,
    }

    /// Accessible name for a wrapped Markdown table region (`<div class="md-table" role="region" aria-label="…">`):
    /// the plain text of its non-empty header cells joined by `, `, or `"Table"` when every header cell is empty.
    fn table_region_label(headers: &[String]) -> String {
        let mut parts = Vec::new();
        for cell in headers {
            let normalized: String = cell.split_whitespace().collect::<Vec<_>>().join(" ");
            if !normalized.is_empty() {
                parts.push(normalized);
            }
        }
        if parts.is_empty() {
            "Table".to_string()
        } else {
            parts.join(", ")
        }
    }

    impl Writer {
        fn push(&mut self, html: &str) {
            if self.image.is_none() {
                self.out.last_mut().expect("a buffer").push_str(html);
            }
        }

        fn text(&mut self, text: &str) {
            if self.in_head {
                if let Some(cell) = self.table_headers.last_mut() {
                    cell.push_str(text);
                }
            }
            if let Some((_, _, alt)) = self.image.as_mut() {
                alt.push_str(text);
                return;
            }
            crate::escape_text(text, self.out.last_mut().expect("a buffer"));
        }
    }

    // Preserve delimiters and existing percent escapes. The trusted URL check still
    // decides which hosts, schemes and characters are allowed after encoding.
    fn url_attribute(value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        for b in value.bytes() {
            match b {
                b'&' => out.push_str("&amp;"),
                b' ' | 128..=255 => out.push_str(&format!("%{b:02X}")),
                _ => out.push(b as char),
            }
        }
        out
    }

    /// The `href` of a link, as trusted HTML takes it:
    /// - `#heading`: a heading of this page, as `#c-heading`;
    /// - `setup.md`, `../guide/setup.md#install`: a file of the folder, as its URL (`/docs/setup/`, `/docs/guide/setup/#c-install`);
    /// - `/docs/setup/#install`: a page of the folder by its URL, with the heading's id prefixed; another path as written;
    /// - `https://…` as written.
    ///
    /// A heading that the page does not have, a file that is not in the folder or is a draft, and anything else stop the build.
    fn link(dest: &str, source: &Source, site: &Site) -> Result<String, String> {
        let escaped = url_attribute(dest);
        let refused = || {
            format!(
                "the link {dest} is not one the page can have: a heading of this page (#heading), a Markdown file of the folder (setup.md, ../guide/setup.md#heading), a path of the site (/about), or https://…"
            )
        };
        if let Some(fragment) = dest.strip_prefix('#') {
            return heading(&source.ids, fragment, "this page").map(|id| format!("#c-{id}"));
        }
        if dest.starts_with("https://") {
            return hermet_syntax::trusted_href_ok(&escaped)
                .then_some(escaped)
                .ok_or_else(refused);
        }
        if dest.starts_with("//") || has_scheme(dest) {
            return Err(refused());
        }
        let (before, fragment) = dest
            .split_once('#')
            .map_or((dest, None), |(b, f)| (b, Some(f)));
        let (path, query) = before.split_once('?').map_or((before, ""), |(p, q)| (p, q));
        let query = if before.contains('?') {
            format!("?{}", url_attribute(query))
        } else {
            String::new()
        };
        if path.starts_with('/') {
            let ids = site
                .urls
                .get(path)
                .or_else(|| site.urls.get(format!("{path}/").as_str()));
            // A draft's URL, when no page of the folder has it: the link would lead nowhere, as one to the file does
            if ids.is_none() {
                if let Some(rel) = site
                    .draft_urls
                    .get(path)
                    .or_else(|| site.draft_urls.get(format!("{path}/").as_str()))
                {
                    return Err(format!("the link {dest} is to the page of {rel}, which is a draft (draft = true): its page is not generated"));
                }
            }
            // A heading of a page whose path has no language: the Gate sends the visitor to the page in a language
            // chosen for them, whose headings are not this language's
            if let (None, Some(fragment)) = (ids, fragment) {
                if let Some(urls) = site
                    .redirected
                    .get(path)
                    .or_else(|| site.redirected.get(format!("{path}/").as_str()))
                {
                    // The URL in a language whose page has the heading, this one's first; or else in the first language
                    let name = percent_decoded(fragment);
                    let url = urls
                        .iter()
                        .find(|url| site.urls.get(**url).is_some_and(|ids| ids.contains(&name)))
                        .or(urls.first())
                        .copied()
                        .unwrap_or(path);
                    return Err(format!(
                        "the link {dest} names a heading of a page by its path without a language: {path} is sent to the page in a language chosen for the visitor, whose headings may not be these. Link to the heading in one language ({url}{query}#{fragment}), or to {path} without a heading"
                    ));
                }
            }
            let href = match (ids, fragment) {
                (Some(ids), Some(fragment)) => format!(
                    "{path}{query}#c-{}",
                    encoded(&heading(ids, fragment, path)?)
                ),
                _ => escaped,
            };
            return hermet_syntax::trusted_href_ok(&href)
                .then_some(href)
                .ok_or_else(refused);
        }
        let Some(target) = resolve(&source.rel, &percent_decoded(path)) else {
            return Err(match site.language {
                Some(language) => format!("the link {dest} leaves the folder of {language}: a relative link is to a page of the same language. Link to a page in another language with its URL (/ja/docs/setup/)"),
                None => format!("the link {dest} leaves the folder"),
            });
        };
        if !target.ends_with(".md") {
            return Err(format!("the link {dest} names a file that is not Markdown: a relative link is to a Markdown file of the folder (setup.md). Link to another file with its path from the root (/images/a.png)"));
        }
        if site.drafts.contains(target.as_str()) {
            return Err(format!("the link {dest} is to {target}, which is a draft (draft = true): its page is not generated"));
        }
        let Some((url, ids)) = site.pages.get(target.as_str()) else {
            if let (Some(language), Some((tag, url))) =
                (site.language, site.elsewhere.get(target.as_str()))
            {
                return Err(format!("the link {dest} is to {target}, which is not in {language} ({tag} has it): a relative link is to a page of the same language. Link to the page in another language with its URL ({url})"));
            }
            return Err(format!(
                "the link {dest} is to {target}, and the folder has no such file"
            ));
        };
        let href = match fragment {
            Some(fragment) => format!(
                "{url}{query}#c-{}",
                encoded(&heading(ids, fragment, &target)?)
            ),
            None => format!("{url}{query}"),
        };
        hermet_syntax::trusted_href_ok(&href)
            .then_some(href)
            .ok_or_else(refused)
    }

    /// The id of a heading of a page, named in a link as written or percent-encoded.
    fn heading(ids: &[String], fragment: &str, page: &str) -> Result<String, String> {
        let name = percent_decoded(fragment);
        if ids.contains(&name) {
            return Ok(name);
        }
        let listed = if ids.is_empty() {
            "it has no heading".to_string()
        } else {
            format!("its headings are #{}", ids.join(", #"))
        };
        Err(format!(
            "the link names #{fragment}, and {page} has no heading of that id ({listed})"
        ))
    }

    fn has_scheme(href: &str) -> bool {
        let Some(colon) = href.find(':') else {
            return false;
        };
        let scheme = &href[..colon];
        !scheme.contains('/')
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    }

    /// `rel` resolved against the folder of `from` (both paths from the folder). `None` when it leaves the folder.
    fn resolve(from: &str, rel: &str) -> Option<String> {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        for segment in rel.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        Some(parts.join("/"))
    }

    fn percent_decoded(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && b[i + 1].is_ascii_hexdigit()
                && b[i + 2].is_ascii_hexdigit()
            {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("two hex digits"));
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// An id in a link with a path: percent-encoded where it is not ASCII (trusted HTML takes such a link in ASCII,
    /// and a browser decodes the fragment to find the heading).
    fn encoded(id: &str) -> String {
        let mut out = String::new();
        for b in id.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    #[cfg(test)]
    pub(super) fn convert_for_test(
        rel: &str,
        text: &str,
        others: &[(&str, &str)],
    ) -> Result<String, Vec<(usize, String)>> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let tmp = std::env::temp_dir().join(format!(
            "hermet-md-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        for (path, body) in std::iter::once((rel, text)).chain(others.iter().copied()) {
            let file = tmp.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, body).unwrap();
        }
        let mut sources = Vec::new();
        for (path, _) in std::iter::once((rel, text)).chain(others.iter().copied()) {
            sources.push(read_one(&tmp, path, "/d/", "")?);
        }
        let _ = fs::remove_dir_all(&tmp);
        let site = Site {
            pages: sources
                .iter()
                .filter(|s| !s.draft)
                .map(|s| (s.rel.as_str(), (s.url.as_str(), &s.ids)))
                .collect(),
            urls: sources
                .iter()
                .filter(|s| !s.draft)
                .map(|s| (s.url.as_str(), &s.ids))
                .collect(),
            drafts: sources
                .iter()
                .filter(|s| s.draft)
                .map(|s| s.rel.as_str())
                .collect(),
            draft_urls: sources
                .iter()
                .filter(|s| s.draft)
                .map(|s| (s.url.as_str(), s.rel.as_str()))
                .collect(),
            language: None,
            elsewhere: BTreeMap::new(),
            redirected: BTreeMap::new(),
        };
        convert(&sources[0], &site)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::read::{convert_for_test as convert, slug};

    #[test]
    fn markdown_folders_in_constants_and_statics() {
        const DOCS: crate::Markdown = crate::markdown!("content").at("/docs/");
        static STRICT: crate::Markdown = DOCS.require_all_languages();

        assert_eq!(STRICT.at, "/docs/");
        assert!(STRICT.all_languages);
    }

    fn ok(text: &str) -> String {
        let html = convert("a.md", text, &[]).unwrap();
        crate::TrustedHtml::checked(html.clone()).unwrap_or_else(|why| panic!("{why}\n{html}"));
        html
    }

    fn refused(text: &str, others: &[(&str, &str)]) -> Vec<(usize, String)> {
        convert("a.md", text, others).unwrap_err()
    }

    #[test]
    fn commonmark_tables_footnotes_and_code() {
        let html = ok(concat!(
            "# Title\n\nSome *em* and **strong** and `code` & \\<b>.\nA [link](https://example.com/?a=1&b=2 \"T\").\n\n",
            "## Step 2: Build\n\n- one\n- two\n\n3. three\n4. four\n\n> quoted\n\n---\n\n",
            "```rust ignore\nfn main() { let a = \"<x>\"; }\n```\n\n    indented\n\n",
            "| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n\n",
            "Note[^n] and again[^n].\n\n[^n]: The note.\n\n![A cat](/images/cat.png)\n"
        ));
        assert_eq!(
            html,
            concat!(
                "<h1 id=\"c-title\">Title</h1>\n",
                "<p>Some <em>em</em> and <strong>strong</strong> and <code>code</code> &amp; &lt;b&gt;.\n",
                "A <a href=\"https://example.com/?a=1&amp;b=2\" title=\"T\">link</a>.</p>\n",
                "<h2 id=\"c-step-2-build\">Step 2: Build</h2>\n",
                "<ul>\n<li>one</li>\n<li>two</li>\n</ul>\n<ol start=\"3\">\n<li>three</li>\n<li>four</li>\n</ol>\n",
                "<blockquote>\n<p>quoted</p>\n</blockquote>\n<hr>\n",
                "<pre tabindex=\"0\"><code class=\"language-rust\">fn main() { let a = \"&lt;x&gt;\"; }\n</code></pre>\n",
                "<pre tabindex=\"0\"><code>indented\n</code></pre>\n",
                "<div class=\"md-table\" role=\"region\" aria-label=\"a, b, c\" tabindex=\"0\"><table>\n<thead>\n<tr><th scope=\"col\" class=\"align-left\">a</th><th scope=\"col\" class=\"align-center\">b</th><th scope=\"col\" class=\"align-right\">c</th></tr>\n</thead>\n",
                "<tbody>\n<tr><td class=\"align-left\">1</td><td class=\"align-center\">2</td><td class=\"align-right\">3</td></tr>\n</tbody>\n</table></div>\n",
                "<p>Note<sup id=\"c-fnref:1\"><a href=\"#c-fn:1\" role=\"doc-noteref\">1</a></sup> and again<sup id=\"c-fnref:1-2\"><a href=\"#c-fn:1\" role=\"doc-noteref\">1</a></sup>.</p>\n",
                "<p><img src=\"/images/cat.png\" alt=\"A cat\"></p>\n",
                "<section class=\"footnotes\" role=\"doc-endnotes\" aria-labelledby=\"c-fn:label\">\n<div id=\"c-fn:label\" role=\"region\" lang=\"en\" aria-label=\"Footnotes\" aria-hidden=\"true\"></div>\n<ol>\n<li id=\"c-fn:1\">\n<p>The note. <a href=\"#c-fnref:1\" role=\"doc-backlink\" lang=\"en\" aria-label=\"Back to reference 1\"><span aria-hidden=\"true\">\u{21a9}\u{fe0e}</span></a></p>\n</li>\n</ol>\n</section>\n",
            )
        );
    }

    #[test]
    fn table_region_label_from_headers() {
        // Inline code, emphasis, and special characters are escaped in aria-label and pass TrustedHtml.
        let html = ok("# T\n\n| `A` & *B* | \"C\" & \\<D> |\n|---|---|\n| 1 | 2 |\n");
        assert!(
            html.contains("<div class=\"md-table\" role=\"region\" aria-label=\"A &amp; B, &quot;C&quot; &amp; &lt;D&gt;\" tabindex=\"0\"><table>\n"),
            "{html}"
        );
        // Non-ASCII headers are kept in the document's language.
        let html = ok("# 項目\n\n| 項目 | 状態 |\n|---|---|\n| 設定 | 完了 |\n");
        assert!(
            html.contains("<div class=\"md-table\" role=\"region\" aria-label=\"項目, 状態\" tabindex=\"0\"><table>\n"),
            "{html}"
        );
        // Empty header cells fall back to "Table".
        let html = ok("# Empty\n\n|   |   |\n|---|---|\n| 1 | 2 |\n");
        assert!(
            html.contains("<div class=\"md-table\" role=\"region\" aria-label=\"Table\" tabindex=\"0\"><table>\n"),
            "{html}"
        );
    }

    #[test]
    fn control_characters_name_the_source_line() {
        let found = refused(
            "+++\ntitle = \"T\"\n+++\nA\u{c}B\n\n```\nok\na\u{7f}b\n```\n\n![a\u{7f}b](/x.png)\n",
            &[],
        );
        assert_eq!(
            found.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
            [4, 8, 11]
        );
        assert!(found[0].1.contains("U+000C"));
        ok("# A\n\n```\na\tb\n```\n");
    }

    #[test]
    fn html_and_what_is_not_read_stop_with_the_line() {
        let found = refused(
            "# T\n\nText <span>x</span>.\n\n<div>\nblock\n</div>\n\n```c++\nx\n```\n",
            &[],
        );
        let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [3, 3, 5, 9], "{found:?}");
        assert!(
            found[0]
                .1
                .starts_with("HTML in Markdown is not read (<span>"),
            "{found:?}"
        );
        assert!(
            found[2]
                .1
                .starts_with("HTML in Markdown is not read (<div>"),
            "{found:?}"
        );
        assert!(found[3].1.contains("language-…): c++"), "{found:?}");
        // The lines count the block at the top
        let found = refused("+++\ntitle = \"T\"\n+++\n\n<p>x</p>\n", &[]);
        assert_eq!(found[0].0, 5, "{found:?}");
        // What is not turned on stays text: strikethrough, task lists, heading attributes, math
        assert_eq!(ok("# T\n\n~~a~~ $x$\n\n- [ ] task\n\n## H {#id}\n"), "<h1 id=\"c-t\">T</h1>\n<p>~~a~~ $x$</p>\n<ul>\n<li>[ ] task</li>\n</ul>\n<h2 id=\"c-h-id\">H {#id}</h2>\n");
    }

    #[test]
    fn links_to_files_and_headings_of_the_folder() {
        let others = [
            ("guide/setup.md", "# Setup\n\n## Install\n\n## 見出し 一\n"),
            ("guide/index.md", "# Guide\n"),
            ("old.md", "+++\ndraft = true\n+++\n# Old\n"),
        ];
        let text = concat!(
            "# A\n\n## Top\n\n",
            "[1](#top) [2](guide/setup.md) [3](./guide/setup.md#install) [4](guide/setup.md#%E8%A6%8B%E5%87%BA%E3%81%97-%E4%B8%80) ",
            "[5](/d/guide/setup/#install) [6](/d/guide/setup#install) [7](/about#team) [8](https://example.com/a#b) [9](guide/index.md?x=1&y=2#guide)\n"
        );
        let html = convert("a.md", text, &others).unwrap();
        assert!(html.contains(concat!(
            "<a href=\"#c-top\">1</a> <a href=\"/d/guide/setup/\">2</a> <a href=\"/d/guide/setup/#c-install\">3</a> ",
            "<a href=\"/d/guide/setup/#c-%E8%A6%8B%E5%87%BA%E3%81%97-%E4%B8%80\">4</a> <a href=\"/d/guide/setup/#c-install\">5</a> ",
            "<a href=\"/d/guide/setup#c-install\">6</a> <a href=\"/about#team\">7</a> <a href=\"https://example.com/a#b\">8</a> ",
            "<a href=\"/d/guide/?x=1&amp;y=2#c-guide\">9</a>"
        )), "{html}");
        crate::TrustedHtml::checked(html).unwrap();
        // Each link that leads nowhere is named, with its line
        let text = "# A\n\n[1](#nowhere)\n[2](guide/setup.md#gone)\n[3](missing.md)\n[4](old.md)\n[5](../up.md)\n[6](cat.png)\n[7](http://example.com/)\n[8](mailto:a@example.com)\n[9](/d/guide/setup/#gone)\n";
        let found = convert("a.md", text, &others).unwrap_err();
        let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [3, 4, 5, 6, 7, 8, 9, 10, 11], "{found:?}");
        assert!(
            found[0].1.contains(
                "#nowhere, and this page has no heading of that id (its headings are #a)"
            ),
            "{found:?}"
        );
        assert!(found[1].1.contains("guide/setup.md has no heading of that id (its headings are #setup, #install, #見出し-一)"), "{found:?}");
        assert!(
            found[2]
                .1
                .contains("missing.md, and the folder has no such file"),
            "{found:?}"
        );
        assert!(found[3].1.contains("which is a draft"), "{found:?}");
        assert!(found[4].1.contains("leaves the folder"), "{found:?}");
        assert!(found[5].1.contains("not Markdown"), "{found:?}");
        assert!(
            found[6].1.contains("is not one the page can have"),
            "{found:?}"
        );
        assert!(
            found[7].1.contains("is not one the page can have"),
            "{found:?}"
        );
        assert!(
            found[8]
                .1
                .contains("/d/guide/setup/ has no heading of that id"),
            "{found:?}"
        );
        // A link by its path to the page a draft would have, with and without the slash and with a heading
        let text = "# A\n\n[1](/d/old/)\n[2](/d/old)\n[3](/d/old/#old)\n[4](/d/old#old)\n";
        let found = convert("a.md", text, &others).unwrap_err();
        assert_eq!(
            found.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
            [3, 4, 5, 6],
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .all(|(_, why)| why.contains("is to the page of old.md, which is a draft")),
            "{found:?}"
        );
        // A page of the folder at that URL owns it: no draft is named
        let owned = [
            ("old/index.md", "# Old again\n"),
            ("old.md", "+++\ndraft = true\n+++\n"),
        ];
        let html = convert("a.md", "# A\n\n[1](/d/old/)\n", &owned).unwrap();
        assert!(html.contains("<a href=\"/d/old/\">1</a>"), "{html}");
        // An image is a file of the site by its path
        let found = refused("# A\n\n![a](cat.png)\n", &[]);
        assert!(
            found[0].0 == 3 && found[0].1.contains("an image is a file of the site"),
            "{found:?}"
        );
    }

    #[test]
    fn unicode_and_spaces_in_urls() {
        let html = ok("# A\n\n[Tokyo](https://ja.wikipedia.org/wiki/東京) ![figure](</図 1.png>) [file](/file%20a?q=図&x=1)");
        assert!(
            html.contains("href=\"https://ja.wikipedia.org/wiki/%E6%9D%B1%E4%BA%AC\""),
            "{html}"
        );
        assert!(html.contains("src=\"/%E5%9B%B3%201.png\""), "{html}");
        assert!(
            html.contains("href=\"/file%20a?q=%E5%9B%B3&amp;x=1\""),
            "{html}"
        );
        refused("# A\n\n![figure](//example.com/図.png)", &[]);
    }

    #[test]
    fn an_image_inside_the_text_of_an_image_is_text() {
        // The outer image keeps its file, and its alt is the whole text (CommonMark's rendering of the same)
        let html = ok("# A\n\n![outer ![inner](/inner.png) *tail* [link](missing.md) `c`](/outer.png \"T\") after\n");
        assert_eq!(html, "<h1 id=\"c-a\">A</h1>\n<p><img src=\"/outer.png\" alt=\"outer inner tail link c\" title=\"T\"> after</p>\n");
        // Two levels
        let html = ok("# A\n\n![a ![b ![c](/c.png)](/b.png)](/a.png)\n");
        assert_eq!(
            html,
            "<h1 id=\"c-a\">A</h1>\n<p><img src=\"/a.png\" alt=\"a b c\"></p>\n"
        );
    }

    #[test]
    fn headings_get_ids_in_any_script_once() {
        assert_eq!(slug("Step 2: Build"), "step-2-build");
        assert_eq!(slug("見出し 一"), "見出し-一");
        assert_eq!(slug("🚀 Launch!"), "🚀-launch");
        assert_eq!(slug("नमस्ते दुनिया"), "नमस्ते-दुनिया");
        assert_eq!(slug("a % b :~: c"), "a--b--c");
        assert_eq!(slug("?!"), "section");
        let html = ok("# A\n\n## Same\n\n## Same\n\n## Same-1\n");
        assert_eq!(html, "<h1 id=\"c-a\">A</h1>\n<h2 id=\"c-same\">Same</h2>\n<h2 id=\"c-same-1\">Same</h2>\n<h2 id=\"c-same-1-1\">Same-1</h2>\n");
    }

    #[test]
    fn footnote_labels_match_the_parser() {
        let html = ok("# A\n\nText[^Note] and [^NOTE].\n\n[^note]: The note.\n");
        assert_eq!(html.matches("<li id=\"c-fn:").count(), 1);
        assert!(html.contains("id=\"c-fnref:1-2\""));
        let found = refused("# A\n\nText[^a].\n\n[^A]: First\n\n[^a]: Second\n", &[]);
        assert_eq!(
            found,
            [(
                7,
                "the footnote [^a] is defined twice (first on line 5)".to_string()
            )]
        );
    }

    #[test]
    fn footnotes_written_and_referenced() {
        let found = refused("# A\n\nText.\n\n[^unused]: Never referenced.\n", &[]);
        assert_eq!(
            found,
            [(
                5,
                "the footnote [^unused] is written and never referenced".to_string()
            )]
        );
        // A note without a paragraph at its end gets the link back in one of its own
        let html = ok("# A\n\nText[^a].\n\n[^a]:\n    ```\n    code\n    ```\n");
        assert!(html.contains("<section class=\"footnotes\" role=\"doc-endnotes\" aria-labelledby=\"c-fn:label\">\n<div id=\"c-fn:label\" role=\"region\" lang=\"en\" aria-label=\"Footnotes\" aria-hidden=\"true\"></div>\n<ol>\n"), "{html}");
        assert!(html.contains("<li id=\"c-fn:1\">\n<pre tabindex=\"0\"><code>code\n</code></pre>\n<p><a href=\"#c-fnref:1\" role=\"doc-backlink\" lang=\"en\" aria-label=\"Back to reference 1\"><span aria-hidden=\"true\">\u{21a9}\u{fe0e}</span></a></p>"), "{html}");
    }

    #[test]
    fn footnotes_mark_english_labels_and_inherit_document_lang() {
        let dir = temp("footnotes-languages");
        // Multi-language folder (.locales()): both English and Japanese pages keep <section> and <ol> without lang="en"
        let folder = folder_of(
            &dir,
            "content",
            &[
                ("en/index.md", "# Docs\n\nText[^1].\n\n[^1]: Note.\n"),
                (
                    "ja/index.md",
                    "# ドキュメント\n\n本文[^1]。\n\n[^1]: 脚注。\n",
                ),
            ],
        )
        .at("/docs/");
        let read = super::read(&folder, true, Some(&LANGUAGES)).unwrap();
        let page = |url: &str| read.pages.iter().find(|page| page.url() == url).unwrap();
        let expected_section = "<section class=\"footnotes\" role=\"doc-endnotes\" aria-labelledby=\"c-fn:label\">\n<div id=\"c-fn:label\" role=\"region\" lang=\"en\" aria-label=\"Footnotes\" aria-hidden=\"true\"></div>\n<ol>\n";
        let expected_back = "<a href=\"#c-fnref:1\" role=\"doc-backlink\" lang=\"en\" aria-label=\"Back to reference 1\"><span aria-hidden=\"true\">\u{21a9}\u{fe0e}</span></a>";
        for url in ["/docs/", "/ja/docs/"] {
            let body = page(url).body();
            let body = body.as_str();
            assert!(body.contains(expected_section), "{body}");
            assert!(body.contains(expected_back), "{body}");
        }
        // Single-language site without .locales() using a custom Japanese layout.html:
        // <section> and <ol> inherit <html lang="ja"> while only the label element and backlink carry lang="en"
        let ja_layout = "<!doctype html>\n<html lang=\"ja\">\n<head>\n<title>{title}</title>\n{hermet:head}\n</head>\n<body>\n<main>{body}</main>\n</body>\n</html>\n";
        let single = folder_of(
            &dir,
            "single-ja",
            &[
                ("layout.html", ja_layout),
                ("index.md", "# 文書\n\n本文[^1]。\n\n[^1]: 脚注の本文。\n"),
            ],
        );
        let read = super::read(&single, true, None).unwrap();
        let html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(&read.pages[0]))
        });
        assert!(html.contains("<html lang=\"ja\">"), "{html}");
        assert!(html.contains(expected_section), "{html}");
        assert!(
            html.contains(&format!(
                "<li id=\"c-fn:1\">\n<p>脚注の本文。 {expected_back}</p>\n</li>"
            )),
            "{html}"
        );
        assert!(
            !html.contains("<section class=\"footnotes\" role=\"doc-endnotes\" lang=\"en\""),
            "{html}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn page_information_at_the_top() {
        let found = convert(
            "a.md",
            "+++\ntitle = 3\nauthor = \"x\"\ndraft = \"yes\"\norder = 1.5\n+++\n",
            &[],
        )
        .unwrap_err();
        assert_eq!(
            found,
            [
                (2, "title is text in quotes, not integer".to_string()),
                (
                    3,
                    "author is not read here: the keys are title, description, order, draft"
                        .to_string()
                ),
                (4, "draft is true or false, not string".to_string()),
                (5, "order is a whole number, not float".to_string()),
            ]
        );
        let found = convert("a.md", "+++\ntitle = \"T\"\ntitle =\n+++\n", &[]).unwrap_err();
        assert!(
            found.len() == 1 && found[0].1.starts_with("the block at the top is not TOML"),
            "{found:?}"
        );
        let found = convert("a.md", "+++\ntitle = \"T\"\n", &[]).unwrap_err();
        assert_eq!(found, [(1, "the block of page information that starts with +++ on the first line has no closing +++ line".to_string())]);
        let found = convert("a.md", "Text without a heading.\n", &[]).unwrap_err();
        assert!(found[0].1.starts_with("the page has no title"), "{found:?}");
    }

    #[cfg(unix)]
    #[test]
    fn linked_directories_are_not_followed() {
        let dir = std::env::temp_dir().join(format!("hermet-md-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(".", dir.join("loop")).unwrap();
        let folder = crate::Markdown::__folder(
            Box::leak(dir.to_string_lossy().into_owned().into_boxed_str()),
            "content",
        );
        let error = super::read(&folder, false, None).err().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            error.contains("content/loop: symbolic links are not allowed"),
            "{error}"
        );
    }

    #[test]
    fn markdown_source_names_must_stay_relative_to_their_folder() {
        use super::read::valid_source_path;
        assert!(valid_source_path("guide/v1.0/start-here_2~.md"));
        for path in [
            "/page.md",
            "guide//page.md",
            "./page.md",
            "../page.md",
            "guide/../page.md",
            "C:/page.md",
            r"guide\page.md",
        ] {
            assert!(!valid_source_path(path), "{path}");
        }
    }

    #[test]
    fn markdown_source_names_are_checked_before_reading_the_text() {
        let dir = temp("source-names");
        let folder = folder_of(
            &dir,
            "content",
            &[
                ("ok.md", "# OK\n"),
                ("bad name.md", ""),
                ("other.md", "No title\n"),
            ],
        );
        std::fs::write(dir.join("content/bad name.md"), [0xff]).unwrap();
        let why = super::read(&folder, false, None).err().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            why.contains("content/bad name.md:") && why.contains("rename the file"),
            "{why}"
        );
        assert!(!why.contains("the file is not UTF-8"), "{why}");
        assert!(
            why.contains("content/other.md:1: the page has no title"),
            "{why}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn markdown_source_names_keep_literal_backslashes_distinct_from_subfolders() {
        let dir = temp("source-separators");
        let folder = folder_of(
            &dir,
            "content",
            &[
                ("en/guide/start.md", "# Start\n"),
                ("ja/guide/start.md", "# はじめに\n"),
                (r"ja/guide\start.md", "# Separate file\n"),
                (r"en/part\one/page.md", "# Another page\n"),
            ],
        );
        let why = super::read(&folder, false, Some(&LANGUAGES)).err().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        for file in [r"ja/guide\start.md", r"en/part\one/page.md"] {
            assert!(
                why.lines()
                    .any(|line| line.contains(file) && line.contains("rename the file")),
                "{why}"
            );
        }
        assert!(
            !why.contains("cannot read") && !why.contains("both the page"),
            "{why}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn markdown_source_names_cannot_be_lossy() {
        use std::os::unix::ffi::OsStrExt;
        let dir = temp("source-encoding");
        let folder = folder_of(&dir, "content", &[("index.md", "# Home\n")]);
        let name = std::ffi::OsStr::from_bytes(b"note-\xff.md");
        std::fs::write(dir.join("content").join(name), "# Note\n").unwrap();
        let why = super::read(&folder, false, None).err().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            why.contains("not a UTF-8 path") && !why.contains("cannot read"),
            "{why}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_in_markdown_folder_are_rejected() {
        let base = std::env::temp_dir().join(format!("hermet-md-symlinks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let outside = base.join("outside");
        let outside_docs = outside.join("linked_docs");
        let docs = base.join("content/docs");
        std::fs::create_dir_all(&outside_docs).unwrap();
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(
            outside.join("canary.txt"),
            "# Canary File\nHERMET_SYMLINK_FILE_CANARY_MARKER\n",
        )
        .unwrap();
        std::fs::write(
            outside_docs.join("root_canary.md"),
            "# Root Canary\nHERMET_SYMLINK_ROOT_CANARY_MARKER\n",
        )
        .unwrap();
        std::fs::write(docs.join("real.md"), "# Real\n").unwrap();

        // 1. Symlinked .md file pointing outside the folder
        std::os::unix::fs::symlink(outside.join("canary.txt"), docs.join("leaked.md")).unwrap();
        let docs_folder = crate::Markdown::__folder(
            Box::leak(docs.to_string_lossy().into_owned().into_boxed_str()),
            "content/docs",
        )
        .at("/docs/");
        let err = super::read(&docs_folder, false, None).err().unwrap();
        assert!(
            err.contains("content/docs/leaked.md: symbolic links are not allowed"),
            "{err}"
        );

        let out_file = base.join("out-file");
        std::fs::create_dir_all(&out_file).unwrap();
        let res1 = crate::App::new(&WITH_ORIGIN)
            .markdown(docs_folder, wrapped)
            .write_prerendered(&out_file);
        assert!(res1.is_err(), "symlinked .md file must be rejected");
        assert!(!out_file.join("docs/leaked/index.html").exists());

        // 2. Symlinked .md file pointing to a file inside the same folder
        std::fs::remove_file(docs.join("leaked.md")).unwrap();
        std::os::unix::fs::symlink("real.md", docs.join("alias.md")).unwrap();
        let err = super::read(&docs_folder, false, None).err().unwrap();
        assert!(
            err.contains("content/docs/alias.md: symbolic links are not allowed"),
            "{err}"
        );
        std::fs::remove_file(docs.join("alias.md")).unwrap();

        // 3. Dangling .md symlink
        std::os::unix::fs::symlink(outside.join("does-not-exist.md"), docs.join("dangling.md"))
            .unwrap();
        let err = super::read(&docs_folder, false, None).err().unwrap();
        assert!(
            err.contains("content/docs/dangling.md: symbolic links are not allowed"),
            "{err}"
        );
        std::fs::remove_file(docs.join("dangling.md")).unwrap();

        // 4. Symlinked subdirectory
        std::os::unix::fs::symlink(&outside_docs, docs.join("sub")).unwrap();
        let err = super::read(&docs_folder, false, None).err().unwrap();
        assert!(
            err.contains("content/docs/sub: symbolic links are not allowed"),
            "{err}"
        );
        std::fs::remove_file(docs.join("sub")).unwrap();

        // 5. Symlinked root Markdown folder (with and without trailing slash)
        let linked_docs = base.join("content/linked_docs");
        std::os::unix::fs::symlink(&outside_docs, &linked_docs).unwrap();
        let linked_folder = crate::Markdown::__folder(
            Box::leak(linked_docs.to_string_lossy().into_owned().into_boxed_str()),
            "content/linked_docs",
        )
        .at("/linked/");
        let err = super::read(&linked_folder, false, None).err().unwrap();
        assert!(
            err.contains("content/linked_docs: symbolic links are not allowed"),
            "{err}"
        );

        let linked_trailing = format!("{}/", linked_docs.display());
        let linked_trailing_folder = crate::Markdown::__folder(
            Box::leak(linked_trailing.into_boxed_str()),
            "content/linked_docs/",
        )
        .at("/linked/");
        let err = super::read(&linked_trailing_folder, false, None)
            .err()
            .unwrap();
        assert!(
            err.contains("content/linked_docs: symbolic links are not allowed"),
            "{err}"
        );

        let out_root = base.join("out-root");
        std::fs::create_dir_all(&out_root).unwrap();
        let res2 = crate::App::new(&WITH_ORIGIN)
            .markdown(linked_folder, wrapped)
            .write_prerendered(&out_root);
        assert!(
            res2.is_err(),
            "symlinked root Markdown folder must be rejected"
        );
        assert!(!out_root.join("linked/root_canary/index.html").exists());

        // 6. Symlinked intermediate parent directory in relative path ("linked_parent/linked_docs")
        let linked_parent = base.join("linked_parent");
        std::os::unix::fs::symlink(&outside, &linked_parent).unwrap();
        let nested_via_symlink = linked_parent.join("linked_docs");
        let nested_folder = crate::Markdown::__folder(
            Box::leak(
                nested_via_symlink
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            ),
            "linked_parent/linked_docs",
        )
        .at("/nested/");
        let err = super::read(&nested_folder, false, None).err().unwrap();
        assert!(
            err.contains("linked_parent: symbolic links are not allowed"),
            "{err}"
        );

        // 7. Non-regular file (FIFO) rejected if mkfifo is available
        let fifo = docs.join("pipe.md");
        if std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|s| s.success())
        {
            let err = super::read(&docs_folder, false, None).err().unwrap();
            assert!(
                err.contains("content/docs/pipe.md: not a regular file"),
                "{err}"
            );
            std::fs::remove_file(&fifo).unwrap();
        }

        // 8. Root folder pointing to a regular file (not a directory)
        let file_as_root = crate::Markdown::__folder(
            Box::leak(
                docs.join("real.md")
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            ),
            "content/docs/real.md",
        )
        .at("/docs/");
        let err = super::read(&file_as_root, false, None).err().unwrap();
        assert!(err.contains("not a directory"), "{err}");

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn trailing_backslash_directory_name_is_not_trimmed_on_unix() {
        let base =
            std::env::temp_dir().join(format!("hermet-md-backslash-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let posts = base.join("posts");
        let posts_backslash = base.join(r"posts\");
        std::fs::create_dir_all(&posts).unwrap();
        std::fs::create_dir_all(&posts_backslash).unwrap();
        std::fs::write(posts.join("index.md"), "# From Posts\n").unwrap();
        std::fs::write(posts_backslash.join("index.md"), "# From Posts Backslash\n").unwrap();

        let posts_folder = crate::Markdown::__folder(
            Box::leak(posts.to_string_lossy().into_owned().into_boxed_str()),
            "posts",
        )
        .at("/posts/");
        let backslash_folder = crate::Markdown::__folder(
            Box::leak(
                posts_backslash
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            ),
            r"posts\",
        )
        .at("/posts/");

        let pages = super::read(&posts_folder, false, None).unwrap().pages;
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].title(), "From Posts");

        let backslash_pages = super::read(&backslash_folder, false, None).unwrap().pages;
        assert_eq!(backslash_pages.len(), 1);
        assert_eq!(backslash_pages[0].title(), "From Posts Backslash");

        let backslash_with_slash = format!("{}/", posts_backslash.display());
        let backslash_with_slash_folder =
            crate::Markdown::__folder(Box::leak(backslash_with_slash.into_boxed_str()), r"posts\/")
                .at("/posts/");
        let backslash_with_slash_pages = super::read(&backslash_with_slash_folder, false, None)
            .unwrap()
            .pages;
        assert_eq!(backslash_with_slash_pages.len(), 1);
        assert_eq!(
            backslash_with_slash_pages[0].title(),
            "From Posts Backslash"
        );

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_folder_is_read_in_its_order() {
        let dir = std::env::temp_dir().join(format!("hermet-md-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |path: &str, body: &str| {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, body).unwrap();
        };
        write(
            "index.md",
            "+++\ntitle = \"Home\"\ndescription = \"The start\"\norder = 1\n+++\nSee [b](b.md).\n",
        );
        write("b.md", "\u{feff}# B\n");
        write(
            "hidden.md",
            "\u{feff}+++\r\ndraft = true\r\n+++\r\n# Hidden\r\n",
        );
        write("a.md", "# A\n");
        write("y/index.md", "# Y\n");
        write("y/a.md", "# Y A\n");
        write("z.md", "+++\norder = 2\n+++\n# Z\n");
        write(
            "draft.md",
            "+++\ndraft = true\n+++\nNo title is needed in a draft.\n",
        );
        write(".hidden", "passed over");
        let folder = crate::Markdown::__folder(
            Box::leak(dir.to_string_lossy().into_owned().into_boxed_str()),
            "content",
        )
        .at("/docs/");
        let pages = super::read(&folder, false, None).unwrap().pages;
        let urls: Vec<&str> = pages.iter().map(|p| p.url()).collect();
        assert_eq!(
            urls,
            [
                "/docs/",
                "/docs/z/",
                "/docs/a/",
                "/docs/b/",
                "/docs/y/",
                "/docs/y/a/"
            ]
        );
        let home = &pages[0];
        assert_eq!(
            (home.title(), home.description()),
            ("Home", Some("The start"))
        );
        assert_eq!(
            home.body().as_str(),
            "<p>See <a href=\"/docs/b/\">b</a>.</p>\n"
        );
        assert_eq!(home.previous(), None);
        assert_eq!(home.next().map(|e| e.title()), Some("Z"));
        assert_eq!(pages[3].title(), "B");
        assert_eq!(pages[3].entry().source_hash(), sha("\u{feff}# B\n"));
        assert_eq!(pages[5].next(), None);
        assert_eq!(pages[2].previous().map(|e| e.source()), Some("z.md"));
        assert_eq!(pages[1].entry().order(), Some(2));
        assert_eq!(
            pages[1].entry().source_hash(),
            crate::markdown::tests::sha("+++\norder = 2\n+++\n# Z\n")
        );
        assert_eq!(home.pages().len(), 6);

        // Every problem of every file, each with the file
        write("a/index.md", "# A again\n");
        write("cat.png", "");
        write("bad.md", "# Bad\n\n<br>\n");
        let why = super::read(&folder, false, None).err().unwrap();
        assert!(
            why.starts_with("3 problem(s) in the Markdown of content:\n"),
            "{why}"
        );
        assert!(
            why.contains("\n  content/cat.png: only Markdown files (.md) are read"),
            "{why}"
        );
        assert!(
            why.contains(
                "\n  content/a.md and content/a/index.md are both the page /docs/a/: rename one"
            ),
            "{why}"
        );
        assert!(
            why.contains("\n  content/bad.md:3: HTML in Markdown is not read (<br>"),
            "{why}"
        );
        let why = super::read(
            &crate::Markdown::__folder(folder.dir, "content").at("docs"),
            false,
            None,
        )
        .err()
        .unwrap();
        assert_eq!(why, "content: .at(\"docs\"): it starts and ends with /");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    struct Wrapped(String);
    impl crate::Islands for Wrapped {}
    impl crate::DocumentTemplate for Wrapped {}
    impl crate::Template for Wrapped {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(&format!(
                "<!doctype html><html><head></head><body><main>{}</main></body></html>",
                self.0
            ));
        }
    }

    fn wrapped(page: &crate::MarkdownPage) -> Wrapped {
        Wrapped(format!("{}|{}", page.title(), page.body().as_str()))
    }

    async fn home() -> crate::Result<Wrapped> {
        Ok(Wrapped("home".into()))
    }

    static WITH_ORIGIN: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: Some("https://example.com"),
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    /// The render program writes the pages of the folder after the manifest's own, with their canonical URLs and in
    /// sitemap.xml; a page of the folder at a URL another route answers stops it
    #[test]
    fn the_manifest_writes_the_folder() {
        let dir = std::env::temp_dir().join(format!("hermet-md-app-{}", std::process::id()));
        let out = dir.join("out");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(dir.join("content/index.md"), "# Docs\n\nSee [a](a.md).\n").unwrap();
        std::fs::write(dir.join("content/a.md"), "# A\n").unwrap();
        let folder = crate::Markdown::__folder(
            Box::leak(
                dir.join("content")
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            ),
            "content",
        )
        .at("/docs/");
        let app = crate::App::new(&WITH_ORIGIN)
            .page(crate::Page::at("/", home).prerender())
            .markdown(folder, wrapped);
        assert_eq!(app.write_prerendered(&out), Ok(3));
        assert_eq!(
            std::fs::read_to_string(out.join("docs/index.html")).unwrap(),
            "<!doctype html><html><head><link rel=\"canonical\" href=\"https://example.com/docs/\"></head><body><main>Docs|<h1 id=\"c-docs\">Docs</h1>\n<p>See <a href=\"/docs/a/\">a</a>.</p>\n</main></body></html>\n"
        );
        assert!(out.join("docs/a/index.html").exists());
        let rules = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert_eq!(
            rules
                .lines()
                .filter(|l| l.starts_with('/'))
                .collect::<Vec<_>>(),
            ["/", "/docs/", "/docs/a/"]
        );
        assert_eq!(
            std::fs::read_to_string(out.join("sitemap.xml")).unwrap(),
            hermet_syntax::sitemap_xml(
                &[
                    "https://example.com/",
                    "https://example.com/docs/",
                    "https://example.com/docs/a/"
                ]
                .map(String::from)
            )
        );

        // Another route answers /docs/a: the generated file would be served in its place
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let why = crate::App::new(&WITH_ORIGIN)
            .page(crate::Page::at("/docs/{slug}", home).until_deploy())
            .markdown(folder, wrapped)
            .write_prerendered(&other)
            .unwrap_err();
        assert!(why.starts_with("/docs/a/: a page of the Markdown of content (a.md), and the page at /docs/{slug} answers it"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A whole document that writes {hermet:head}, as a template of a site does
    struct WithHead(String);
    impl crate::Islands for WithHead {}
    impl crate::DocumentTemplate for WithHead {}
    impl crate::Template for WithHead {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(&format!("<!doctype html><html><head><title>t</title>{}</head><body><main>{}</main></body></html>", crate::head(), self.0));
        }
    }

    fn with_head(page: &crate::MarkdownPage) -> WithHead {
        WithHead(page.body().as_str().to_string())
    }

    async fn plain() -> crate::Result<WithHead> {
        Ok(WithHead("plain".into()))
    }

    static WITH_STYLE_SRC: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'; script-src 'none'; style-src 'none'; base-uri 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: None,
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    /// A folder in a temporary directory, with these files: what `hermet::markdown!` gives for it
    fn folder_of(dir: &std::path::Path, name: &str, files: &[(&str, &str)]) -> crate::Markdown {
        for (rel, text) in files {
            let file = dir.join(name).join(rel);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        crate::Markdown::__folder(
            Box::leak(
                dir.join(name)
                    .to_string_lossy()
                    .into_owned()
                    .into_boxed_str(),
            ),
            Box::leak(name.to_string().into_boxed_str()),
        )
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hermet-md-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out")).unwrap();
        dir
    }

    fn styles(html: &str) -> Vec<String> {
        html.split("<style>")
            .skip(1)
            .map(|rest| rest.split("</style>").next().unwrap().to_string())
            .collect()
    }

    /// A site with standard pages, pages from a function of the site's own (with and without a style.css) and a page
    /// that is not from Markdown: each has the CSS meant for it in its <head>, and a policy that allows that CSS and
    /// no other
    #[test]
    fn the_pages_of_a_folder_have_its_css_and_its_policy() {
        let dir = temp("css");
        let out = dir.join("out");
        let layout = "<!doctype html><html><head><title>{title}</title>{hermet:head}</head><body>{body}</body></html>";
        // A layout with a <style>, as a template of a site has one: after the document, with a class of its own
        let styled = "<!doctype html><html><head><title>{title}</title>{hermet:head}</head><body><main class=\"article\">{body}</main></body></html>\n<style>\n.article h1 { color: blue }\n</style>\n";
        let app = crate::App::new(&WITH_STYLE_SRC)
            .page(crate::Page::at("/", plain).prerender())
            .markdown(
                folder_of(
                    &dir,
                    "docs",
                    &[
                        ("index.md", "# Docs\n"),
                        ("style.css", "\u{feff}h1 { color: green }\r\n"),
                    ],
                )
                .at("/docs/"),
                super::page,
            )
            .markdown(
                folder_of(&dir, "bare", &[("index.md", "# Bare\n")]).at("/bare/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "own",
                    &[
                        ("index.md", "# Own\n"),
                        ("layout.html", layout),
                        ("style.css", "h1 { color: red }"),
                    ],
                )
                .at("/own/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "plain",
                    &[("index.md", "# Plain\n"), ("layout.html", layout)],
                )
                .at("/plain/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "styled",
                    &[
                        ("index.md", "# Styled\n"),
                        ("layout.html", styled),
                        ("style.css", "h1 { color: red }"),
                    ],
                )
                .at("/styled/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "wide",
                    &[("index.md", "# Wide\n"), ("layout.html", styled)],
                )
                .at("/wide/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "blog",
                    &[
                        ("index.md", "# Blog\n"),
                        ("style.css", "h1 { color: blue }"),
                    ],
                )
                .at("/blog/"),
                with_head,
            )
            .markdown(
                folder_of(
                    &dir,
                    "notes",
                    &[
                        ("index.md", "# Notes\n"),
                        ("style.css", "/* nothing yet */\n"),
                    ],
                )
                .at("/notes/"),
                with_head,
            );
        // The site's head is the one of this test, whatever another test of this process set first
        assert_eq!(
            crate::with_head(Some(""), || app.write_prerendered(&out)),
            Ok(9)
        );

        let html = |at: &str| std::fs::read_to_string(out.join(at).join("index.html")).unwrap();
        let rules = hermet_syntax::prerender::parse_headers(
            &std::fs::read_to_string(out.join("_headers")).unwrap(),
        );
        let policy = |at: &str| {
            rules
                .iter()
                .find(|(path, _)| path == at)
                .unwrap()
                .1
                .iter()
                .find(|(name, _)| name == "content-security-policy")
                .unwrap()
                .1
                .clone()
        };
        let allowed = |css: &str| {
            format!(
                "default-src 'none'; script-src 'none'; style-src 'sha256-{}'; base-uri 'none'",
                hermet_syntax::base64(&hermet_syntax::sha256(css.as_bytes()))
            )
        };
        let order = super::read::LAYERS;
        let standard = format!(
            "@layer markdown-default {{\n{}\n}}\n",
            hermet_syntax::css::minify(super::read::STANDARD_CSS)
        );
        let own = |css: &str| format!("@layer markdown {{\n{css}\n}}\n");

        // The standard page with a style.css: both, each in its layer, after the order of the layers
        let docs = format!("{order}{standard}{}", own("h1{color:green}"));
        assert_eq!(
            (styles(&html("docs")), policy("/docs/")),
            (vec![docs.clone()], allowed(&docs))
        );
        // The standard page alone: the standard CSS
        let bare = format!("{order}{standard}");
        assert_eq!(
            (styles(&html("bare")), policy("/bare/")),
            (vec![bare.clone()], allowed(&bare))
        );
        // With a layout.html the standard CSS is not there: the folder's style.css alone
        let own_css = format!("{order}{}", own("h1{color:red}"));
        assert_eq!(
            (styles(&html("own")), policy("/own/")),
            (vec![own_css.clone()], allowed(&own_css))
        );
        // The <style> of a layout.html: in the layer of layouts, with its class renamed as in the page, from the
        // folder's path (two folders with the same layout.html get two names). No <style> of the file is in the page
        // as written: the one <style> there is the folder's, allowed by the folder's policy
        for (at, written, css) in [
            ("styled", "styled", Some("h1{color:red}")),
            ("wide", "wide", None),
        ] {
            let name =
                hermet_syntax::css::local_class_name(&format!("{written}/layout.html"), "article");
            let all = format!(
                "{order}@layer layout {{\n.{name} h1{{color:blue}}\n}}\n{}",
                css.map(own).unwrap_or_default()
            );
            assert_eq!(
                (styles(&html(at)), policy(&format!("/{at}/"))),
                (vec![all.clone()], allowed(&all)),
                "{at}"
            );
            assert!(
                html(at).contains(&format!("<main class=\"{name}\"><h1 "))
                    && !html(at).contains("article\"")
                    && !html(at).contains(".article "),
                "{}",
                html(at)
            );
        }
        // A function of the site's own with a style.css: the folder's CSS, and no standard CSS
        let blog = format!("{order}{}", own("h1{color:blue}"));
        assert_eq!(
            (styles(&html("blog")), policy("/blog/")),
            (vec![blog.clone()], allowed(&blog))
        );
        // A layout.html alone, a style.css with no rule, and a page that is not from Markdown: the site's head and policy
        for at in ["plain", "notes", ""] {
            assert!(styles(&html(at)).is_empty(), "{at}");
            assert_eq!(
                policy(&format!("/{at}{}", if at.is_empty() { "" } else { "/" })),
                WITH_STYLE_SRC.csp
            );
        }
        // The check static generation runs on every finished page passes: each <style> is allowed by its page's policy
        for at in [
            "/docs/", "/bare/", "/own/", "/plain/", "/styled/", "/wide/", "/blog/", "/notes/", "/",
        ] {
            assert_eq!(
                hermet_syntax::prerender::check_page(
                    at,
                    &html(at.trim_matches('/')),
                    &rules,
                    &|_| true
                ),
                Vec::<String>::new(),
                "{at}"
            );
        }
        // And it is that page's policy that allows it: the docs page under the policy of the blog does not pass
        let mut swapped = rules.clone();
        let blog_headers = swapped
            .iter()
            .find(|(path, _)| path == "/blog/")
            .unwrap()
            .1
            .clone();
        swapped
            .iter_mut()
            .find(|(path, _)| path == "/docs/")
            .unwrap()
            .1 = blog_headers;
        assert_eq!(
            hermet_syntax::prerender::check_page("/docs/", &html("docs"), &swapped, &|_| true)
                .len(),
            1
        );
        // No policy gained 'self', and no file was written for the CSS
        assert!(
            !std::fs::read_to_string(out.join("_headers"))
                .unwrap()
                .contains("'self'")
                && !out.join("assets").exists()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The `<script>` of a folder's layout.html (Issue #350): its JS is a file of the folder's pages alone, allowed by
    /// their policy alone, loaded as a Client Island's is (with the page, on the pages that have its element, or
    /// later), beside the site's own JS and under the site's one import map
    #[test]
    fn the_pages_of_a_folder_have_its_js_and_its_policy() {
        use hermet_syntax::{base64, module_script, sha256};
        let dir = temp("js");
        let out = dir.join("out");
        let hash = |text: &str| format!("'sha256-{}'", base64(&sha256(text.as_bytes())));
        // The site: a Client Island for one element, and a module (so the site has an import map)
        for (file, text) in [
            ("src/components/menu.html", "<x-menu><slot></slot></x-menu>\n<script for=\"x-menu\">customElements.define(\"x-menu\", class extends HTMLElement {});</script>\n"),
            ("src/modules/chart.js", "export const draw = () => {};\n"),
        ] {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), text).unwrap();
        }
        let map = "{\"imports\":{\"chart\":\"/assets/chart.1.js\"},\"integrity\":{\"/assets/chart.1.js\":\"sha256-CCC=\"}}";
        let menu = crate::ElementScript {
            elements: &["x-menu"],
            src: "/assets/menu.2.js",
            integrity: "MMM=",
        };
        let site_head: &'static str = format!(
            "<script type=\"importmap\">{map}</script>{}",
            menu.head_tag()
        )
        .leak();
        let site_csp: &'static str = format!("default-src 'none'; script-src {} 'sha256-CCC=' 'sha256-MMM='; style-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'", hash(map)).leak();
        let generated: &'static crate::Generated = Box::leak(Box::new(crate::Generated {
            head: site_head,
            csp: site_csp,
            form_redirects: &[],
            fixed_files: &[],
            public_origin: None,
            base_path: "",
            page_scripts: vec![menu].leak(),
            files: &[],
            html_key: "",
            websocket_classes: None,
            page_styles: &[],
            lazy_head: None,
        }));

        let layout = |body: &str, script: &str| {
            format!("<!doctype html><html><head><title>{{title}}</title>{{hermet:head}}</head><body>{body}</body></html>\n{script}\n")
        };
        let toc = "\ncustomElements.define(\"x-toc\", class extends HTMLElement {});\n";
        let late = "customElements.define(\"x-late\", class extends HTMLElement { async connectedCallback() { (await import(\"chart\")).draw(); } });";
        let every = "document.documentElement.dataset.ready = \"1\";";
        let for_toc = format!("<script for=\"x-toc\">{toc}</script>");
        let app = crate::App::new(generated)
            .page(crate::Page::at("/", plain).prerender())
            // The element is in the pages of /a/ and not in the pages of /b/: the two folders have the same <script>
            .markdown(
                folder_of(
                    &dir,
                    "a",
                    &[
                        ("index.md", "# A\n"),
                        (
                            "layout.html",
                            &layout("<x-menu><x-toc>{body}</x-toc></x-menu>", &for_toc),
                        ),
                    ],
                )
                .at("/a/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "b",
                    &[
                        ("index.md", "# B\n"),
                        ("layout.html", &layout("<main>{body}</main>", &for_toc)),
                    ],
                )
                .at("/b/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "c",
                    &[
                        ("index.md", "# C\n"),
                        (
                            "layout.html",
                            &layout(
                                "<x-late>{body}</x-late>",
                                &format!("<script for=\"x-late\" load=\"visible\">{late}</script>"),
                            ),
                        ),
                    ],
                )
                .at("/c/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "d",
                    &[
                        ("index.md", "# D\n"),
                        (
                            "layout.html",
                            &layout("<main>{body}</main>", &format!("<script>{every}</script>")),
                        ),
                    ],
                )
                .at("/d/"),
                super::page,
            )
            .markdown(
                folder_of(
                    &dir,
                    "e",
                    &[
                        ("index.md", "# E\n"),
                        ("layout.html", &layout("<main>{body}</main>", "")),
                    ],
                )
                .at("/e/"),
                super::page,
            );
        assert_eq!(
            crate::with_head(Some(site_head), || app.write_prerendered(&out)),
            Ok(6)
        );

        let html = |at: &str| std::fs::read_to_string(out.join(at).join("index.html")).unwrap();
        let rules = hermet_syntax::prerender::parse_headers(
            &std::fs::read_to_string(out.join("_headers")).unwrap(),
        );
        let policy = |at: &str| {
            rules
                .iter()
                .find(|(path, _)| path == at)
                .unwrap()
                .1
                .iter()
                .find(|(name, _)| name == "content-security-policy")
                .unwrap()
                .1
                .clone()
        };
        let asset = |js: &str| hermet_syntax::folder_script_asset(js);
        let file = |js: &str| {
            std::fs::read_to_string(out.join(asset(js).0.trim_start_matches('/'))).unwrap()
        };
        let with = |tokens: &[String]| {
            site_csp.replacen(
                " 'sha256-MMM=';",
                &format!(" 'sha256-MMM=' {};", tokens.join(" ")),
                1,
            )
        };

        // The JS of each <script> is a file named by its contents, under /assets/hermet/. Two folders with the same
        // <script> share one: three files for four folders with a <script>
        for js in [toc, late, every] {
            assert!(
                asset(js).0.starts_with("/assets/hermet/markdown.") && file(js) == js,
                "{}",
                asset(js).0
            );
        }
        assert_eq!(
            std::fs::read_dir(out.join("assets/hermet"))
                .unwrap()
                .count(),
            3
        );
        // No page has the <script> as it was written
        for at in ["a", "b", "c", "d", "e", ""] {
            assert!(
                !html(at).contains("customElements")
                    && !html(at).contains("dataset")
                    && !html(at).contains(" for="),
                "{at}: {}",
                html(at)
            );
        }
        // One import map on every page (the pages of /e/ are written with the head of the process, which another
        // test may have set: they are not looked at for what the site's head holds)
        for at in ["a", "b", "c", "d", ""] {
            assert_eq!(html(at).matches("type=\"importmap\"").count(), 1, "{at}");
        }

        // for="x-toc": after the site's scripts, on the page that has the element. The policy of the folder's pages
        // is the site's with the file's hash, and nothing else is changed
        let (toc_path, toc_integrity) = asset(toc);
        let toc_tag = module_script(&toc_path, &toc_integrity);
        assert!(
            html("a").contains(&format!("{site_head}{toc_tag}</head>")),
            "{}",
            html("a")
        );
        assert_eq!(policy("/a/"), with(&[format!("'sha256-{toc_integrity}'")]));
        // The page without the element loses the <script>, and the site's own for="x-menu" as well
        assert!(
            html("b").contains(&format!("<script type=\"importmap\">{map}</script></head>")),
            "{}",
            html("b")
        );
        assert_eq!(policy("/b/"), policy("/a/"));

        // load="visible": not a <script src> of the page. The site's import map has the file's integrity, and a loader
        // with this file alone is right after it. The policy has the new import map's hash in place of the old one's
        let (late_path, late_integrity) = asset(late);
        let late_map = map.replacen(
            "\"}}",
            &format!("\",{late_path:?}:\"sha256-{late_integrity}\"}}}}"),
            1,
        );
        let loader = hermet_syntax::client::loader(
            &[hermet_syntax::client::Later {
                elements: vec!["x-late".into()],
                when: hermet_syntax::client::When::Visible,
                path: late_path.clone(),
                integrity: late_integrity.clone(),
                body: String::new(),
            }],
            "",
        );
        assert!(
            loader.contains(&format!("[\"x-late\",{late_path:?}]")) && !loader.contains("x-menu"),
            "{loader}"
        );
        assert!(
            html("c").contains(&format!(
                "<script type=\"importmap\">{late_map}</script><script>{loader}</script></head>"
            )),
            "{}",
            html("c")
        );
        assert!(!html("c").contains(&format!("src={late_path:?}")));
        assert_eq!(
            policy("/c/"),
            site_csp
                .replacen(&hash(map), "", 1)
                .replacen("script-src  ", "script-src ", 1)
                .replacen(
                    " 'sha256-MMM=';",
                    &format!(
                        " 'sha256-MMM=' {} 'sha256-{late_integrity}' {};",
                        hash(&late_map),
                        hash(&loader)
                    ),
                    1
                )
        );

        // Without for: on every page of the folder, with the page
        let (every_path, every_integrity) = asset(every);
        assert!(
            html("d").contains(&format!(
                "{}</head>",
                module_script(&every_path, &every_integrity)
            )),
            "{}",
            html("d")
        );
        assert_eq!(
            policy("/d/"),
            with(&[format!("'sha256-{every_integrity}'")])
        );

        // A folder without a <script> and a page that is not from Markdown: the site's head and policy, as before
        for at in ["e", ""] {
            assert!(!html(at).contains("/assets/hermet/"), "{at}");
            assert_eq!(
                policy(&format!("/{at}{}", if at.is_empty() { "" } else { "/" })),
                site_csp
            );
        }
        // The check static generation runs on every finished page passes, each page under its own policy
        for at in ["/a/", "/b/", "/c/", "/d/", "/"] {
            assert_eq!(
                hermet_syntax::prerender::check_page(
                    at,
                    &html(at.trim_matches('/')),
                    &rules,
                    &|_| true
                ),
                Vec::<String>::new(),
                "{at}"
            );
        }
        // And it is that page's policy that allows the loader (the check reads the scripts written in the page): the
        // page of /c/ under the site's policy does not pass
        let mut swapped = rules.clone();
        let site_headers = swapped
            .iter()
            .find(|(path, _)| path == "/")
            .unwrap()
            .1
            .clone();
        swapped
            .iter_mut()
            .find(|(path, _)| path == "/c/")
            .unwrap()
            .1 = site_headers;
        assert_eq!(
            hermet_syntax::prerender::check_page("/c/", &html("c"), &swapped, &|_| true).len(),
            1
        );
        // No policy gained 'self', a host or 'unsafe-…': hashes alone
        let all = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert!(
            !all.contains("'self'")
                && !all.contains("unsafe")
                && !all.contains("https:")
                && all.matches("trusted-types 'none'").count() == 6,
            "{all}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The `<script>` of a layout.html follows the rules of a Client Island's `<script>`, and each problem comes with
    /// the file and the line of the `<script>`
    #[test]
    fn the_script_of_a_layout_is_read_as_a_client_island_s_is() {
        let dir = temp("js-rules");
        for (file, text) in [
            ("src/components/nav/menu.html", "<x-menu><slot></slot></x-menu>\n<script for=\"x-menu x-menu-item\">customElements.define(\"x-menu\", class extends HTMLElement {});</script>\n"),
            ("src/components/card.html", "<div>x</div>\n"),
        ] {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), text).unwrap();
        }
        let layout = |script: &str| {
            format!("<!doctype html>\n<html><head><title>{{title}}</title>{{hermet:head}}</head>\n<body>{{body}}</body></html>\n{script}\n")
        };
        let read = |name: &str, script: &str| {
            super::read(
                &folder_of(
                    &dir,
                    name,
                    &[("index.md", "# A\n"), ("layout.html", &layout(script))],
                ),
                true,
                None,
            )
        };
        let problem = |script: &str| read("content", script).err().unwrap();

        // What is read: the JS as written, and what for and load say
        let ok = read("content", "<script for=\"x-toc x-toc-item\" load=\"media (min-width: 40rem)\">\nstart();\n</script>").unwrap().script.unwrap();
        assert_eq!(ok.body, "\nstart();\n");
        assert_eq!(
            ok.loading,
            hermet_syntax::client::Loading {
                elements: vec!["x-toc".into(), "x-toc-item".into()],
                when: Some(hermet_syntax::client::When::Media(
                    "(min-width: 40rem)".into()
                ))
            }
        );
        assert_eq!(read("content", "").unwrap().script, None);
        // Another folder can name the same element: the two are on no page together
        assert!(read("other", "<script for=\"x-toc\">start();</script>")
            .unwrap()
            .script
            .is_some());

        // An element a <script> of the site names: both would be on the folder's pages
        assert_eq!(problem("<script for=\"x-menu-item\">start();</script>"), "1 problem(s) in the Markdown of content:\n  content/layout.html:4: for=\"x-menu-item\" is also on the <script> of src/components/nav/menu.html: one <script> per element name");
        // What the JS cannot have, what for and load cannot say, and a second <script>
        assert!(problem("<script>\nel.innerHTML = a;\n</script>").contains(
            "\n  content/layout.html:4: innerHTML is not allowed in a Client Island <script>"
        ));
        assert!(
            problem("<script load=\"visible\">start();</script>")
                .contains("\n  content/layout.html:4: load="),
            "{}",
            problem("<script load=\"visible\">start();</script>")
        );
        assert!(problem("<script for=\"toc\">start();</script>")
            .contains("\n  content/layout.html:4: "));
        assert!(problem("<script>one();</script>\n<script>two();</script>")
            .ends_with("\n  content/layout.html:5: only one <script> is allowed"));
        // A static import is stopped on a site with modules, as in a Client Island, and only there
        let import = "<script>\nimport { draw } from \"chart\";\ndraw();\n</script>";
        assert!(read("content", import).is_ok());
        std::fs::create_dir_all(dir.join("src/modules")).unwrap();
        std::fs::write(dir.join("src/modules/.gitkeep"), "").unwrap();
        assert!(read("content", import).is_ok());
        std::fs::write(
            dir.join("src/modules/chart.js"),
            "export const draw = () => {};\n",
        )
        .unwrap();
        let why = problem(import);
        assert!(
            why.contains("\n  content/layout.html:4: line 2 of the <script>: ")
                && why.contains("is a static import, and a Client Island <script> cannot have one"),
            "{why}"
        );

        // A folder whose pages a function of the site's own makes: its layout.html is not read, so it has no JS
        let own = super::read(
            &folder_of(
                &dir,
                "content",
                &[
                    ("index.md", "# A\n"),
                    ("layout.html", &layout("<script>el.innerHTML = a;</script>")),
                ],
            ),
            false,
            None,
        )
        .unwrap();
        assert!(own.script.is_none() && own.warnings.len() == 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    static WITH_CSS_FILE: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'; script-src 'none'; style-src 'self'; base-uri 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: None,
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    /// On a site whose own CSS is a file (css = "external"), the CSS of a folder is a file too: written once with the
    /// pages, linked with its integrity before the site's CSS, under the policy the site had
    #[test]
    fn on_a_site_with_its_css_in_a_file_the_css_of_a_folder_is_a_file() {
        let dir = temp("css-file");
        let out = dir.join("out");
        let site = "<link rel=\"stylesheet\" href=\"/assets/site.0123456789abcdef.css\" integrity=\"sha256-S=\">";
        let app = crate::App::new(&WITH_CSS_FILE)
            .page(crate::Page::at("/", plain).prerender())
            .markdown(
                folder_of(
                    &dir,
                    "docs",
                    &[
                        ("index.md", "# Docs\n"),
                        ("a.md", "# A\n"),
                        ("style.css", "h1 { color: green }"),
                    ],
                )
                .at("/docs/"),
                super::page,
            );
        assert_eq!(
            crate::with_head(Some(site), || app.write_prerendered(&out)),
            Ok(3)
        );
        let css = format!(
            "{}@layer markdown-default {{\n{}\n}}\n@layer markdown {{\nh1{{color:green}}\n}}\n",
            super::read::LAYERS,
            hermet_syntax::css::minify(super::read::STANDARD_CSS)
        );
        let (path, integrity) = hermet_syntax::folder_css_asset(&css);
        assert_eq!(
            std::fs::read_to_string(out.join(path.trim_start_matches('/'))).unwrap(),
            css
        );
        let link = format!(
            "<link rel=\"stylesheet\" href=\"{path}\" integrity=\"sha256-{integrity}\">{site}"
        );
        for at in ["docs/index.html", "docs/a/index.html"] {
            let html = std::fs::read_to_string(out.join(at)).unwrap();
            assert!(html.contains(&link) && styles(&html).is_empty(), "{html}");
        }
        let home = std::fs::read_to_string(out.join("index.html")).unwrap();
        assert!(
            home.contains(&format!("<title>t</title>{site}</head>")),
            "{home}"
        );
        let rules = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert_eq!(rules.matches(WITH_CSS_FILE.csp).count(), 3, "{rules}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// On a site with split CSS (css = "split") mixing ordinary pages and a Markdown folder with its own style.css:
    /// every page keeps the shared base stylesheet, the folder CSS stays on its own pages, each page keeps only the
    /// scoped template stylesheets whose classes it uses, and every linked stylesheet has a matching file and SRI hash.
    #[test]
    fn on_a_site_with_split_css_folder_and_scoped_styles_stay_isolated() {
        let dir = temp("css-split");
        let out = dir.join("out");
        let asset = |prefix: &str, css: &'static str| -> (&'static str, &'static str) {
            let digest = hermet_syntax::sha256(css.as_bytes());
            let path: &'static str = format!(
                "/assets/{prefix}.{}.css",
                &hermet_syntax::hex(&digest)[..16]
            )
            .leak();
            let link: &'static str =
                hermet_syntax::stylesheet_link(path, &hermet_syntax::base64(&digest)).leak();
            (path, link)
        };
        let (base_css, card_css, nav_css) = (
            "body{margin:0}",
            ".card_a{color:red}",
            ".nav_b{display:flex}",
        );
        let (base_path, base_link) = asset("site", base_css);
        let (card_path, card_link) = asset("style-components-card", card_css);
        let (nav_path, nav_link) = asset("style-components-nav", nav_css);
        let page_styles: &'static [crate::PageStyle<'static>] = Box::leak(Box::new([
            crate::PageStyle {
                classes: &["card_a"],
                tag: card_link,
            },
            crate::PageStyle {
                classes: &["nav_b"],
                tag: nav_link,
            },
        ]));
        let files: &'static [(&'static str, &'static str)] = Box::leak(Box::new([
            (base_path, base_css),
            (card_path, card_css),
            (nav_path, nav_css),
        ]));
        let generated: &'static crate::Generated = Box::leak(Box::new(crate::Generated {
            files,
            page_styles,
            ..WITH_CSS_FILE
        }));
        let head: &'static str = format!("{base_link}{card_link}{nav_link}").leak();
        async fn card() -> crate::Result<WithHead> {
            Ok(WithHead("<div class=\"card_a\">card</div>".into()))
        }
        let doc_page = |page: &crate::MarkdownPage| {
            WithHead(format!(
                "<nav class=\"nav_b\"></nav>{}",
                page.body().as_str()
            ))
        };
        let app = crate::App::new(generated)
            .page(crate::Page::at("/", plain).prerender())
            .page(crate::Page::at("/card", card).prerender())
            .markdown(
                folder_of(
                    &dir,
                    "docs",
                    &[
                        ("index.md", "# Docs\n"),
                        ("a.md", "# A\n"),
                        ("style.css", "h1 { color: green }"),
                    ],
                )
                .at("/docs/"),
                doc_page,
            );
        assert_eq!(
            crate::with_head(Some(head), || app.write_prerendered(&out)),
            Ok(4)
        );

        let folder_css = format!(
            "{}@layer markdown {{\nh1{{color:green}}\n}}\n",
            super::read::LAYERS
        );
        let (folder_path, folder_integrity) = hermet_syntax::folder_css_asset(&folder_css);
        let folder_link = hermet_syntax::stylesheet_link(&folder_path, &folder_integrity);

        let stylesheets = |html: &str| -> Vec<(String, String)> {
            html.split("<link rel=\"stylesheet\" href=\"")
                .skip(1)
                .map(|rest| {
                    let (href, rest) = rest.split_once("\" integrity=\"").unwrap();
                    let integrity = rest.split_once('"').unwrap().0;
                    (href.to_string(), integrity.to_string())
                })
                .collect()
        };
        let expected: &[(&str, String)] = &[
            ("index.html", base_link.to_string()),
            ("card.html", format!("{base_link}{card_link}")),
            (
                "docs/index.html",
                format!("{folder_link}{base_link}{nav_link}"),
            ),
            (
                "docs/a/index.html",
                format!("{folder_link}{base_link}{nav_link}"),
            ),
        ];
        for (file, links) in expected {
            let html = std::fs::read_to_string(out.join(file)).unwrap();
            assert!(
                html.contains(&format!("<title>t</title>{links}</head>"))
                    && styles(&html).is_empty(),
                "{file}: {html}"
            );
            let found = stylesheets(&html);
            assert!(!found.is_empty(), "{file}: no stylesheets");
            for (href, integrity) in found {
                let body = std::fs::read_to_string(out.join(href.trim_start_matches('/'))).unwrap();
                assert_eq!(
                    integrity,
                    format!(
                        "sha256-{}",
                        hermet_syntax::base64(&hermet_syntax::sha256(body.as_bytes()))
                    ),
                    "{file}: {href}"
                );
            }
        }
        let rules = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert_eq!(rules.matches(WITH_CSS_FILE.csp).count(), 4, "{rules}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The standard page: {nav} follows the subfolders, a subfolder without an index.md is its name as text, and the
    /// pages before and after are the ones above and below in {nav}. The folder's list keeps the order of 0.12.0
    #[test]
    fn the_standard_page_has_a_navigation_that_follows_the_subfolders() {
        let dir = temp("nav");
        let folder = folder_of(
            &dir,
            "content",
            &[
                (
                    "index.md",
                    "+++\ntitle = \"Home\"\ndescription = \"Where <it> starts\"\n+++\n# Welcome\n",
                ),
                ("zebra.md", "+++\norder = 1\n+++\n# Zebra & co\n"),
                (
                    "guide/index.md",
                    "+++\ntitle = \"Guide\"\norder = 2\n+++\ntext\n",
                ),
                ("guide/setup.md", "# Setup\n"),
                ("guide/deep/more.md", "# More\n"),
                ("api/one.md", "# One\n"),
                ("about.md", "# About\n"),
            ],
        )
        .at("/docs/");
        let read = super::read(&folder, true, None).unwrap();
        assert!(read.warnings.is_empty());
        // The folder's list, as a page function of the site's own gets it: by order, then by URL
        let listed: Vec<&str> = read.pages[0]
            .pages()
            .iter()
            .map(|entry| entry.url())
            .collect();
        assert_eq!(
            listed,
            [
                "/docs/zebra/",
                "/docs/guide/",
                "/docs/",
                "/docs/about/",
                "/docs/api/one/",
                "/docs/guide/deep/more/",
                "/docs/guide/setup/"
            ]
        );
        let html = |url: &str| {
            crate::Template::to_html(&super::page(
                read.pages.iter().find(|page| page.url() == url).unwrap(),
            ))
        };

        let setup = html("/docs/guide/setup/");
        let nav = concat!(
            "<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n",
            "<li><a href=\"/docs/\">Home</a></li>\n",
            "<li><a href=\"/docs/zebra/\">Zebra &amp; co</a></li>\n",
            "<li><a href=\"/docs/guide/\">Guide</a>\n<ul>\n",
            "<li><span>deep</span>\n<ul>\n<li><a href=\"/docs/guide/deep/more/\">More</a></li>\n</ul>\n</li>\n",
            "<li><a href=\"/docs/guide/setup/\" aria-current=\"page\">Setup</a></li>\n",
            "</ul>\n</li>\n",
            "<li><a href=\"/docs/about/\">About</a></li>\n",
            "<li><span>api</span>\n<ul>\n<li><a href=\"/docs/api/one/\">One</a></li>\n</ul>\n</li>\n",
            "</ul>\n</nav>",
        );
        assert!(setup.contains(nav), "{setup}");
        assert_eq!(setup.matches("aria-current").count(), 1);
        let turn = "<nav class=\"md-pagination\" aria-label=\"Previous and next\">\n<a href=\"/docs/guide/deep/more/\" rel=\"prev\"><span>Previous</span> More</a>\n<a href=\"/docs/about/\" rel=\"next\"><span>Next</span> About</a>\n</nav>";
        assert!(setup.contains(turn), "{setup}");
        // The first and the last page of {nav} have one link each
        let home = html("/docs/");
        assert!(home.contains("aria-label=\"Previous and next\">\n<a href=\"/docs/zebra/\" rel=\"next\"><span>Next</span> Zebra &amp; co</a>\n</nav>"), "{home}");
        assert!(html("/docs/api/one/").contains("aria-label=\"Previous and next\">\n<a href=\"/docs/about/\" rel=\"prev\"><span>Previous</span> About</a>\n</nav>"));
        // The standard layout: the title and the description, escaped, a skip link before {nav}, and the content in <main>
        assert!(home.starts_with("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<title>Home</title>\n<meta name=\"description\" content=\"Where &lt;it&gt; starts\">\n"), "{home}");
        let skip =
            "<a class=\"md-skip-link\" href=\"#md-content\" lang=\"en\">Skip to main content</a>";
        let skip_at = home.find(skip).expect("skip link missing");
        let nav_at = home.find("<nav class=\"md-nav\"").expect("nav missing");
        assert!(skip_at < nav_at, "{home}");
        assert!(home.contains("<main id=\"md-content\" class=\"md-content\" tabindex=\"-1\">\n<h1 id=\"c-welcome\">Welcome</h1>\n\n</main>"), "{home}");
        assert!(html("/docs/zebra/")
            .contains("<title>Zebra &amp; co</title>\n<meta name=\"description\" content=\"\">"));

        // When guide/deep gets an index.md, its entry is a link with that file's title
        std::fs::write(dir.join("content/guide/deep/index.md"), "# Going deeper\n").unwrap();
        let read = super::read(&folder, true, None).unwrap();
        let more = crate::Template::to_html(&super::page(
            read.pages
                .iter()
                .find(|page| page.url() == "/docs/guide/deep/more/")
                .unwrap(),
        ));
        assert!(more.contains("<li><a href=\"/docs/guide/deep/\">Going deeper</a>\n<ul>\n<li><a href=\"/docs/guide/deep/more/\" aria-current=\"page\">More</a></li>\n</ul>\n</li>\n"), "{more}");
        assert!(
            more.contains(
                "<a href=\"/docs/guide/deep/\" rel=\"prev\"><span>Previous</span> Going deeper</a>"
            ),
            "{more}"
        );

        // A folder of one page has no links to other pages
        let one = folder_of(&dir, "one", &[("index.md", "# One\n")]);
        let read = super::read(&one, true, None).unwrap();
        let only = crate::Template::to_html(&super::page(&read.pages[0]));
        assert!(
            !only.contains("md-pagination")
                && only.contains("<li><a href=\"/\" aria-current=\"page\">One</a></li>"),
            "{only}"
        );
        // a.md with a folder a/ beside it is that folder's own page
        let beside = folder_of(&dir, "beside", &[("a.md", "# A\n"), ("a/b.md", "# B\n")]);
        let read = super::read(&beside, true, None).unwrap();
        assert!(crate::Template::to_html(&super::page(&read.pages[0])).contains("<li><a href=\"/a/\" aria-current=\"page\">A</a>\n<ul>\n<li><a href=\"/a/b/\">B</a></li>\n</ul>\n</li>\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The names of a folder's CSS are checked against the CSS that is on the same pages, as a template's are. The
    /// <style> of its layout.html: a class of src/global.css, and a @keyframes name that global.css or a template of
    /// the site has. Its style.css: a @keyframes name that global.css, a template of the site or its own layout.html
    /// has (its classes are not checked). Another folder of Markdown can have the same names
    #[test]
    fn the_names_of_a_folder_s_css_are_checked_against_the_css_on_its_pages() {
        let dir = temp("names");
        // The site: src/global.css and a component with a <style>. The folder is content/, beside src/
        for (file, text) in [
            ("src/global.css", ".wide { max-width: 60rem }\n@keyframes spin { to { rotate: 1turn } }\n@keyframes \"global-fade\" { to { opacity: .5 } }\n"),
            ("src/components/card.html", "<div class=\"box\">x</div>\n<style>\n.box { animation: fade 1s }\n@keyframes fade { from { opacity: 0 } }\n</style>\n"),
        ] {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), text).unwrap();
        }
        let layout = |style: &str| {
            format!("<!doctype html><html><head><title>{{title}}</title>{{hermet:head}}</head><body><main class=\"wide box\">{{body}}</main></body></html>\n<style>\n{style}\n</style>\n")
        };
        let read = |style: &str| {
            super::read(
                &folder_of(
                    &dir,
                    "content",
                    &[("index.md", "# A\n"), ("layout.html", &layout(style))],
                ),
                true,
                None,
            )
        };

        // Names of its own: a class a template of the site also has (each is renamed from its file), and a @keyframes
        // no other file has
        let own =
            read(".box { animation: slide 1s }\n@keyframes slide { from { translate: 0 1rem } }")
                .unwrap();
        assert!(own.css.unwrap().contains("@keyframes slide"));
        // A class of global.css, the @keyframes of global.css, and the @keyframes of a template of the site
        let why = read(".wide { margin: 0 }\n@keyframes spin { to { rotate: 2turn } }\n@keyframes fade { to { opacity: 1 } }").err().unwrap();
        assert!(
            why.starts_with("3 problem(s) in the Markdown of content:"),
            "{why}"
        );
        assert!(why.contains("\n  content/layout.html: the local class .wide has the same name as a class in global.css. Rename one of them"), "{why}");
        assert!(
            why.contains(
                "\n  content/layout.html: @keyframes spin has the same name as one in global.css"
            ),
            "{why}"
        );
        assert!(why.contains("\n  content/layout.html: @keyframes fade has the same name as one in components/card.html"), "{why}");
        // A layout without a <style> names nothing, whatever the site has
        std::fs::write(dir.join("content/layout.html"), "<!doctype html><html><head><title>{title}</title>{hermet:head}</head><body><main class=\"wide\">{body}</main></body></html>").unwrap();
        assert!(super::read(&folder_of(&dir, "content", &[]), true, None).is_ok());

        // The folder's style.css: its @keyframes are on the same pages as the site's CSS and the folder's layout.html.
        // A name that global.css, a template of the site or that layout.html has stops the build
        let with_style = |layout_style: &str, style: &str, standard: bool| {
            super::read(
                &folder_of(
                    &dir,
                    "content",
                    &[("layout.html", &layout(layout_style)), ("style.css", style)],
                ),
                standard,
                None,
            )
        };
        let slide = ".box { animation: slide 1s }\n@keyframes slide { from { translate: 0 1rem } }";
        for (style, name, other) in [
            (
                "@keyframes spin { to { rotate: 3turn } }",
                "spin",
                "global.css",
            ),
            (
                "@keyframes fade { to { opacity: .5 } }",
                "fade",
                "components/card.html",
            ),
            (
                "@keyframes slide { to { translate: 0 0 } }",
                "slide",
                "content/layout.html",
            ),
            // The name is the one a browser reads: in quotes, after @KEYFRAMES, or with an escape, it is the same name
            (
                "@keyframes \"spin\" { to { rotate: 3turn } }",
                "spin",
                "global.css",
            ),
            (
                "@keyframes global-fade { to { opacity: 1 } }",
                "global-fade",
                "global.css",
            ),
            (
                "@KEYFRAMES fade { to { opacity: .5 } }",
                "fade",
                "components/card.html",
            ),
            (
                "@keyframes 'slide' { to { translate: 0 0 } }",
                "slide",
                "content/layout.html",
            ),
            (
                "@Keyframes sl\\69 de { to { translate: 0 0 } }",
                "slide",
                "content/layout.html",
            ),
        ] {
            let why = with_style(slide, style, true).err().unwrap();
            assert!(why.starts_with("1 problem(s) in the Markdown of content:") && why.contains(&format!("\n  content/style.css: @keyframes {name} has the same name as one in {other}")), "{style}: {why}");
        }
        // And two names are not one: a name in another case, and a name in quotes beside another name in quotes
        for style in [
            "@keyframes SPIN { to { rotate: 3turn } }",
            "@keyframes Slide { to { translate: 0 0 } }",
            "@keyframes \"blog-slide\" { to { opacity: .8 } }",
        ] {
            assert!(with_style(slide, style, true).is_ok(), "{style}");
        }
        // The same for a folder given to a page function of the site's own: its layout.html is not read, so only the
        // site's names count
        assert!(
            with_style(slide, "@keyframes spin { to { rotate: 3turn } }", false)
                .err()
                .unwrap()
                .contains(
                    "content/style.css: @keyframes spin has the same name as one in global.css"
                )
        );
        assert!(with_style(slide, "@keyframes slide { to { translate: 0 0 } }", false).is_ok());
        // A class of global.css in style.css is not a problem: that is how the folder changes it on its pages. And a
        // @keyframes of its own passes
        let fine = with_style(
            slide,
            ".wide { max-width: 40rem }\n@keyframes grow { to { scale: 1.1 } }",
            true,
        )
        .unwrap();
        assert!(fine.css.unwrap().contains(".wide{max-width:40rem}"));
        // Another folder of Markdown is on other pages: its style.css and its layout.html can have the same names
        let other = folder_of(
            &dir,
            "blog",
            &[
                ("index.md", "# B\n"),
                ("layout.html", &layout(slide)),
                ("style.css", "@keyframes grow { to { scale: 1.2 } }"),
            ],
        );
        assert!(super::read(&other, true, None).is_ok());
        let again = folder_of(
            &dir,
            "news",
            &[
                ("index.md", "# N\n"),
                (
                    "layout.html",
                    &layout(".box { animation: grow 1s }\n@keyframes grow { to { scale: 2 } }"),
                ),
                ("style.css", "@keyframes slide { to { translate: 1rem 0 } }"),
            ],
        );
        assert!(super::read(&again, true, None).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A symbolic link named layout.html or style.css is reported, and what it names is not read: as for a Markdown
    /// file, nothing from outside the folder gets into a page or into a message of the build
    #[cfg(unix)]
    #[test]
    fn a_linked_layout_or_style_of_a_folder_is_not_read() {
        let dir = temp("own-links");
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        // Each would add problems of its own if it were read (@import, and a value a layout does not have)
        std::fs::write(
            dir.join("outside/linked.css"),
            "@import 'x';\nbody { color: red }\n",
        )
        .unwrap();
        std::fs::write(dir.join("outside/linked.html"), "<p>{nothing}</p>\n").unwrap();
        let folder = folder_of(&dir, "content", &[("index.md", "# A\n")]);
        for (name, target) in [("style.css", "linked.css"), ("layout.html", "linked.html")] {
            std::os::unix::fs::symlink(
                dir.join("outside").join(target),
                dir.join("content").join(name),
            )
            .unwrap();
            for standard in [true, false] {
                let why = super::read(&folder, standard, None).err().unwrap();
                assert!(
                    why.starts_with("1 problem(s) in the Markdown of content:")
                        && why.contains(&format!(
                            "\n  content/{name}: symbolic links are not allowed"
                        )),
                    "{name} {standard}: {why}"
                );
            }
            std::fs::remove_file(dir.join("content").join(name)).unwrap();
        }
        assert!(super::read(&folder, true, None).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// layout.html takes the place of the standard layout; what it cannot hold stops the build with the file and the
    /// line, in the list of the problems of the Markdown files, and so does what style.css cannot hold
    #[test]
    fn layout_html_and_style_css_at_the_root_of_the_folder() {
        let dir = temp("layout");
        let layout = "<!doctype html>\n<html lang=\"ja\">\n<head>\n<title>{title} | Site</title>\n{hermet:head}\n</head>\n<body>\n<header>{nav}</header>\n<article>{body}</article>\n</body>\n</html>\n";
        let folder = folder_of(
            &dir,
            "content",
            &[("index.md", "# 文書\n"), ("layout.html", layout)],
        );
        let read = super::read(&folder, true, None).unwrap();
        assert_eq!(read.css, None);
        let html = crate::with_head(Some("<style>a{}</style>"), || {
            crate::Template::to_html(&super::page(&read.pages[0]))
        });
        assert_eq!(
            html,
            "<!doctype html>\n<html lang=\"ja\">\n<head>\n<title>文書 | Site</title>\n<style>a{}</style>\n</head>\n<body>\n<header><nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ja\">\n<li><a href=\"/\" aria-current=\"page\">文書</a></li>\n</ul>\n</nav></header>\n<article><h1 id=\"c-文書\">文書</h1>\n</article>\n</body>\n</html>\n"
        );
        // A page function of the site's own does not read it: a warning, and the build goes on
        let read = super::read(&folder, false, None).unwrap();
        assert_eq!(read.warnings.len(), 1);
        assert!(read.warnings[0].starts_with("warning: content/layout.html is not used: the pages of content are made by a page function of the site's own"), "{:?}", read.warnings);

        // What the <script> of a layout cannot have is one of them, with the line of the <script>
        std::fs::write(
            dir.join("content/layout.html"),
            layout.replace(
                "<article>{body}</article>",
                "<article>{body}</article>\n<script>go.innerHTML = 1</script>",
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("content/style.css"),
            "h1 { color: red }\nbody { background: url(\"bg.png\") }\n",
        )
        .unwrap();
        std::fs::write(dir.join("content/bad.md"), "# Bad\n\n<br>\n").unwrap();
        std::fs::create_dir_all(dir.join("content/guide")).unwrap();
        std::fs::write(dir.join("content/guide/style.css"), "h1 { color: red }\n").unwrap();
        let why = super::read(&folder, true, None).err().unwrap();
        assert!(
            why.starts_with("4 problem(s) in the Markdown of content:\n"),
            "{why}"
        );
        assert!(why.contains("\n  content/guide/style.css: layout.html and style.css are read at the folder's root only (content/style.css), for all the pages of the folder"), "{why}");
        assert!(
            why.contains(
                "\n  content/layout.html:10: innerHTML is not allowed in a Client Island <script>"
            ),
            "{why}"
        );
        assert!(why.contains("\n  content/style.css:2: url(…) is not allowed in style.css. Name a font or an image in src/global.css"), "{why}");
        assert!(
            why.contains("\n  content/bad.md:3: HTML in Markdown is not read (<br>"),
            "{why}"
        );
        std::fs::remove_file(dir.join("content/guide/style.css")).unwrap();
        std::fs::remove_file(dir.join("content/bad.md")).unwrap();
        std::fs::write(dir.join("content/style.css"), "@import \"a.css\";\n").unwrap();
        std::fs::write(
            dir.join("content/layout.html"),
            layout
                .replace("{nav}", "{menu}")
                .replace("<article>{body}</article>", ""),
        )
        .unwrap();
        let why = super::read(&folder, true, None).err().unwrap();
        assert!(
            why.starts_with("3 problem(s) in the Markdown of content:\n"),
            "{why}"
        );
        assert!(
            why.contains("\n  content/layout.html: {body} is missing: write it once"),
            "{why}"
        );
        assert!(why.contains("\n  content/layout.html:8: {menu} is not a value of layout.html. Its values are {title}, {description}, {body}, {nav}, {pagination} and {hermet:head}"), "{why}");
        assert!(
            why.contains("\n  content/style.css:1: @import is not allowed"),
            "{why}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// English (the default, without a prefix), Japanese at /ja, Arabic at /ar from right to left
    const LANGUAGES: [super::FolderLanguage; 3] = [
        super::FolderLanguage {
            index: 0,
            tag: "en",
            dir: "ltr",
            prefix: None,
            default: true,
        },
        super::FolderLanguage {
            index: 1,
            tag: "ja",
            dir: "ltr",
            prefix: Some("ja"),
            default: false,
        },
        super::FolderLanguage {
            index: 2,
            tag: "ar",
            dir: "rtl",
            prefix: Some("ar"),
            default: false,
        },
    ];

    /// On a site with languages (#381), a folder per language: each language has its own order, its own pages before
    /// and after, its own {nav}, and each page knows its URL in the other languages
    #[test]
    fn a_folder_has_a_folder_per_language() {
        let dir = temp("languages");
        let folder = folder_of(
            &dir,
            "content",
            &[
                ("en/index.md", "+++\norder = 1\n+++\n# Docs\n\nSee [setup](guide/setup.md#install) and [日本語](/ja/docs/).\n"),
                ("en/guide/setup.md", "# Setup\n\n## Install\n\n[Home](../index.md)\n"),
                ("en/zebra.md", "# Zebra\n"),
                ("ja/index.md", "# ドキュメント\n\n[準備](guide/setup.md) and [English](/docs/guide/setup/#install).\n"),
                ("ja/guide/setup.md", "+++\norder = 1\n+++\n# 準備\n"),
                ("ar/zebra.md", "# حمار وحشي\n"),
            ],
        )
        .at("/docs/");
        let read = super::read(&folder, true, Some(&LANGUAGES)).unwrap();
        let urls: Vec<&str> = read.pages.iter().map(|page| page.url()).collect();
        assert_eq!(
            urls,
            [
                "/docs/",
                "/docs/guide/setup/",
                "/docs/zebra/",
                "/ja/docs/guide/setup/",
                "/ja/docs/",
                "/ar/docs/zebra/"
            ]
        );
        let page = |url: &str| read.pages.iter().find(|page| page.url() == url).unwrap();
        // The URL without the language, the language, and the URLs of the same file in each language
        let ja = page("/ja/docs/");
        assert_eq!(
            (ja.path(), ja.language.map(|l| l.tag)),
            ("/docs/", Some("ja"))
        );
        assert_eq!(
            &*ja.urls,
            [
                Some("/docs/".to_string()),
                Some("/ja/docs/".to_string()),
                None
            ]
        );
        assert_eq!(
            &*page("/ar/docs/zebra/").urls,
            [
                Some("/docs/zebra/".to_string()),
                None,
                Some("/ar/docs/zebra/".to_string())
            ]
        );
        // The list, the pages before and after, and the sources: in the page's language only
        assert_eq!(
            ja.pages()
                .iter()
                .map(|entry| entry.source())
                .collect::<Vec<_>>(),
            ["ja/guide/setup.md", "ja/index.md"]
        );
        assert_eq!(
            (ja.previous().map(|e| e.title()), ja.next()),
            (Some("準備"), None)
        );
        assert_eq!(
            page("/docs/zebra/").previous().map(|e| e.url()),
            Some("/docs/guide/setup/")
        );
        assert_eq!(
            (
                page("/ar/docs/zebra/").previous(),
                page("/ar/docs/zebra/").next()
            ),
            (None, None)
        );
        // Links to a file of the folder are to the page in the same language; a link by its path is to that path
        assert_eq!(page("/docs/").body().as_str(), "<h1 id=\"c-docs\">Docs</h1>\n<p>See <a href=\"/docs/guide/setup/#c-install\">setup</a> and <a href=\"/ja/docs/\">日本語</a>.</p>\n");
        assert_eq!(ja.body().as_str(), "<h1 id=\"c-ドキュメント\">ドキュメント</h1>\n<p><a href=\"/ja/docs/guide/setup/\">準備</a> and <a href=\"/docs/guide/setup/#c-install\">English</a>.</p>\n");
        // The standard page: the language and the direction of the page, and {nav} of its language
        let html = |url: &str| crate::Template::to_html(&super::page(page(url)));
        let ar = html("/ar/docs/zebra/");
        assert!(
            ar.starts_with("<!doctype html>\n<html lang=\"ar\" dir=\"rtl\">\n"),
            "{ar}"
        );
        assert!(ar.contains("<nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ar\">\n<li><a href=\"/ar/docs/zebra/\" aria-current=\"page\">حمار وحشي</a></li>\n</ul>\n</nav>"), "{ar}");
        let setup = html("/ja/docs/guide/setup/");
        assert!(
            setup.starts_with("<!doctype html>\n<html lang=\"ja\" dir=\"ltr\">\n"),
            "{setup}"
        );
        assert!(setup.contains("<nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ja\">\n<li><a href=\"/ja/docs/\">ドキュメント</a></li>\n<li><span>guide</span>\n<ul>\n<li><a href=\"/ja/docs/guide/setup/\" aria-current=\"page\">準備</a></li>"), "{setup}");
        assert!(setup.contains("<nav class=\"md-pagination\" lang=\"en\" aria-label=\"Previous and next\">\n<a href=\"/ja/docs/\" rel=\"prev\" lang=\"ja\"><span lang=\"en\">Previous</span> ドキュメント</a>"), "{setup}");
        // The pages a language has not: a warning for each language, with the languages that have them
        assert_eq!(read.warnings.len(), 2, "{:?}", read.warnings);
        assert_eq!(read.warnings[0], "warning: content/ja: not in ja, and a 404 at its URL in ja: zebra.md (written in en, ar). Give .require_all_languages() to the folder to stop the build on a page missing in a language");
        assert!(read.warnings[1].starts_with("warning: content/ar: not in ar, and a 404 at its URL in ar: guide/setup.md (written in en, ja), index.md (written in en, ja). "), "{:?}", read.warnings);
        // ... a problem for each page, when the folder asks for every page in every language
        let why = super::read(&folder.require_all_languages(), true, Some(&LANGUAGES))
            .err()
            .unwrap();
        assert!(
            why.starts_with("3 problem(s) in the Markdown of content:\n"),
            "{why}"
        );
        assert!(why.contains("\n  content/ja/zebra.md: missing (written in en, ar), and .require_all_languages() asks for each page in every language: write it, or take the setting out"), "{why}");
        assert!(
            why.contains("\n  content/ar/index.md: missing (written in en, ja)")
                && why.contains("\n  content/ar/guide/setup.md: missing"),
            "{why}"
        );
        // ... and a warning on a site without languages, where it does nothing
        let plain = folder_of(&dir, "plain", &[("index.md", "# A\n")]).require_all_languages();
        let warnings = super::read(&plain, true, None).unwrap().warnings;
        assert_eq!(warnings, ["warning: plain: .require_all_languages() does nothing on a site without languages (App::locales): take it out"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A translation is the file at the same path in each language's folder: `setup.md` in both, or `setup/index.md` in
    /// both. Two paths for one page (`en/setup.md`, `ja/setup/index.md`) stop the build, missing pages or not
    #[test]
    fn a_translation_is_the_file_at_the_same_path() {
        let dir = temp("same-path");
        let two = &LANGUAGES[..2];
        for (name, en, ja) in [
            ("files", "setup.md", "setup.md"),
            ("folders", "setup/index.md", "setup/index.md"),
        ] {
            let folder = folder_of(
                &dir,
                name,
                &[
                    (&format!("en/{en}"), "# Setup\n"),
                    (&format!("ja/{ja}"), "# 準備\n"),
                ],
            )
            .at("/docs/");
            for strict in [false, true] {
                let folder = if strict {
                    folder.require_all_languages()
                } else {
                    folder
                };
                let read = super::read(&folder, false, Some(two))
                    .unwrap_or_else(|why| panic!("{name} {strict}: {why}"));
                assert!(read.warnings.is_empty(), "{name}: {:?}", read.warnings);
                let urls = [
                    Some("/docs/setup/".to_string()),
                    Some("/ja/docs/setup/".to_string()),
                ];
                assert!(
                    read.pages.iter().all(|page| *page.urls == urls),
                    "{name}: {:?}",
                    read.pages
                );
            }
        }
        let split = folder_of(
            &dir,
            "split",
            &[
                ("en/setup.md", "# Setup\n"),
                ("ja/setup/index.md", "# 準備\n"),
                ("en/other.md", "# Other\n"),
            ],
        )
        .at("/docs/");
        for strict in [false, true] {
            let folder = if strict {
                split.require_all_languages()
            } else {
                split
            };
            let why = super::read(&folder, false, Some(two)).err().unwrap();
            assert_eq!(
                why,
                "1 problem(s) in the Markdown of split:\n  split/en/setup.md and split/ja/setup/index.md are the page /docs/setup/ in two languages, from two paths: a translation is the file at the same path in each language's folder. Name both setup.md, or both setup/index.md"
            );
        }
        // Two files of one language for one page: told once, as on a site without languages
        let twice = folder_of(
            &dir,
            "twice",
            &[
                ("en/a.md", "# A\n"),
                ("en/a/index.md", "# A\n"),
                ("ja/a.md", "# A\n"),
            ],
        )
        .at("/docs/");
        let why = super::read(&twice, false, Some(two)).err().unwrap();
        assert_eq!(why, "1 problem(s) in the Markdown of twice:\n  twice/en/a.md and twice/en/a/index.md are both the page /docs/a/: rename one");
        // A language without a folder: each page is missing in it, and in it alone
        let complete = folder_of(
            &dir,
            "complete",
            &[
                ("en/index.md", "# Docs\n"),
                ("en/setup.md", "# Setup\n"),
                ("ja/index.md", "# 文書\n"),
                ("ja/setup.md", "# 準備\n"),
                ("ja/draft.md", "+++\ndraft = true\n+++\n"),
            ],
        );
        let read = super::read(&complete, false, Some(&LANGUAGES)).unwrap();
        assert_eq!(read.warnings, ["warning: complete/ar: not in ar, and a 404 at its URL in ar: index.md (written in en, ja), setup.md (written in en, ja). Give .require_all_languages() to the folder to stop the build on a page missing in a language"]);
        let why = super::read(&complete.require_all_languages(), false, Some(&LANGUAGES))
            .err()
            .unwrap();
        assert!(why.starts_with("2 problem(s) in the Markdown of complete:\n  complete/ar/index.md: missing (written in en, ja)") && why.contains("\n  complete/ar/setup.md: missing (written in en, ja)"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A heading named on a path without a language stops the build where the Gate sends that path to a language:
    /// the visitor's language may be one whose page has other headings
    #[test]
    fn a_heading_on_a_path_without_a_language_is_refused_where_the_gate_chooses_the_language() {
        let dir = temp("redirected-heading");
        const PREFIXED: [super::FolderLanguage; 2] = [
            super::FolderLanguage {
                index: 0,
                tag: "en",
                dir: "ltr",
                prefix: Some("en"),
                default: true,
            },
            super::FolderLanguage {
                index: 1,
                tag: "ja",
                dir: "ltr",
                prefix: Some("ja"),
                default: false,
            },
        ];
        let start = ("en/start.md", "# Start\n\n## Install\n");
        let with = |name: &str, links: &str| {
            folder_of(
                &dir,
                name,
                &[
                    start,
                    ("en/index.md", "# Docs\n"),
                    ("ja/index.md", &format!("# 文書\n\n{links}\n")),
                ],
            )
            .at("/docs/")
        };
        let bad = with(
            "bad",
            "[a](/docs/start/#install) [b](/docs/start#install) [c](/docs/start/?x=1#instal)",
        );
        let why = super::read(&bad, false, Some(&PREFIXED)).err().unwrap();
        assert_eq!(
            why,
            [
                "3 problem(s) in the Markdown of bad:",
                "bad/ja/index.md:3: the link /docs/start/#install names a heading of a page by its path without a language: /docs/start/ is sent to the page in a language chosen for the visitor, whose headings may not be these. Link to the heading in one language (/en/docs/start/#install), or to /docs/start/ without a heading",
                "bad/ja/index.md:3: the link /docs/start#install names a heading of a page by its path without a language: /docs/start is sent to the page in a language chosen for the visitor, whose headings may not be these. Link to the heading in one language (/en/docs/start/#install), or to /docs/start without a heading",
                "bad/ja/index.md:3: the link /docs/start/?x=1#instal names a heading of a page by its path without a language: /docs/start/ is sent to the page in a language chosen for the visitor, whose headings may not be these. Link to the heading in one language (/en/docs/start/?x=1#instal), or to /docs/start/ without a heading",
            ]
            .join("\n  ")
        );
        // The path alone is the Gate's to send to a language; a URL in one language has that page's headings
        let good = with(
            "good",
            "[a](/docs/start/) [b](/en/docs/start/#install) [c](/about#team) [d](/docs/other#x)",
        );
        let read = super::read(&good, false, Some(&PREFIXED)).unwrap();
        let ja = read
            .pages
            .iter()
            .find(|page| page.url() == "/ja/docs/")
            .unwrap();
        assert_eq!(ja.body().as_str(), "<h1 id=\"c-文書\">文書</h1>\n<p><a href=\"/docs/start/\">a</a> <a href=\"/en/docs/start/#c-install\">b</a> <a href=\"/about#team\">c</a> <a href=\"/docs/other#x\">d</a></p>\n");
        let typo = with("typo", "[b](/en/docs/start/#instal)");
        assert!(super::read(&typo, false, Some(&PREFIXED)).err().unwrap().contains("the link names #instal, and /en/docs/start/ has no heading of that id (its headings are #start, #install)"));
        // The suggestion is in a language whose page has the heading: this one's first
        let both = folder_of(&dir, "both", &[start, ("ja/start.md", "# 開始\n\n## 準備\n"), ("ja/index.md", "# 文書\n\n[a](/docs/start/#準備) [b](/docs/start/#install) [c](start.md#準備)\n")]).at("/docs/");
        let why = super::read(&both, false, Some(&PREFIXED)).err().unwrap();
        assert!(
            why.starts_with("2 problem(s)")
                && why.contains("(/ja/docs/start/#準備)")
                && why.contains("(/en/docs/start/#install)"),
            "{why}"
        );
        // Without a prefix on the default language, the path is the default language's page, and its headings are checked
        let plain = with("plain", "[a](/docs/start/#install)");
        let read = super::read(&plain, false, Some(&LANGUAGES[..2])).unwrap();
        assert!(read.pages.iter().any(|page| page
            .body()
            .as_str()
            .contains("<a href=\"/docs/start/#c-install\">a</a>")));
        let typo = with("plain-typo", "[a](/docs/start/#instal)");
        assert!(super::read(&typo, false, Some(&LANGUAGES[..2]))
            .err()
            .unwrap()
            .contains("the link names #instal, and /docs/start/ has no heading of that id"));
        // and a path the Gate does not send to a language is not looked up: a page in Japanese only is at /ja/docs/only/
        let only = folder_of(
            &dir,
            "plain-only",
            &[
                start,
                ("ja/only.md", "# 唯一\n"),
                ("ja/index.md", "# 文書\n\n[a](/docs/only/#x)\n"),
            ],
        )
        .at("/docs/");
        let read = super::read(&only, false, Some(&LANGUAGES[..2])).unwrap();
        assert!(read.pages.iter().any(|page| page
            .body()
            .as_str()
            .contains("<a href=\"/docs/only/#x\">a</a>")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A page that is a draft in a language is missing there, as a page with no file is, and the message says to publish it
    #[test]
    fn a_draft_in_one_language_is_told_as_a_draft() {
        let dir = temp("draft-translation");
        let folder = folder_of(
            &dir,
            "drafts",
            &[
                ("en/setup.md", "# Setup\n"),
                ("ja/setup.md", "+++\ndraft = true\n+++\n# 準備\n"),
                ("en/guide.md", "# Guide\n"),
            ],
        )
        .at("/docs/");
        let two = &LANGUAGES[..2];
        let read = super::read(&folder, false, Some(two)).unwrap();
        assert_eq!(read.warnings, ["warning: drafts/ja: not in ja, and a 404 at its URL in ja: guide.md (written in en), setup.md (a draft, published in en). Give .require_all_languages() to the folder to stop the build on a page missing in a language"]);
        // Not generated, and not a URL of the page in Japanese
        assert_eq!(
            read.pages.iter().map(|page| page.url()).collect::<Vec<_>>(),
            ["/docs/guide/", "/docs/setup/"]
        );
        assert!(
            read.pages
                .iter()
                .all(|page| page.urls.len() == 2 && page.urls[1].is_none()),
            "{:?}",
            read.pages
        );
        let why = super::read(&folder.require_all_languages(), false, Some(two))
            .err()
            .unwrap();
        assert_eq!(
            why,
            [
                "2 problem(s) in the Markdown of drafts:",
                "drafts/ja/guide.md: missing (written in en), and .require_all_languages() asks for each page in every language: write it, or take the setting out",
                "drafts/ja/setup.md: a draft (draft = true), published in en, and .require_all_languages() asks for each page in every language: publish it, or take the setting out",
            ]
            .join("\n  ")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// On a site with languages, what is not a folder of a language at the root of a folder stops the build, and so
    /// does a relative link to a page of another language: an existing folder is never read as pages in no language
    #[test]
    fn what_is_not_in_the_folder_of_a_language_stops_the_build() {
        let dir = temp("not-languages");
        let folder = folder_of(
            &dir,
            "content",
            &[
                ("index.md", "# Home\n"),
                ("notes.txt", "x"),
                ("JA/index.md", "# A\n"),
                ("guide/setup.md", "# Setup\n"),
                ("en/index.md", "# Docs\n"),
                ("en/only.md", "# Only\n"),
                ("ja/only.md", "# 唯一\n"),
                ("en/style.css", "h1 { color: red }\n"),
                (
                    "ar/index.md",
                    "# Ar\n\n[only](only.md) [up](../en/index.md) [none](none.md)\n",
                ),
            ],
        )
        .at("/docs/");
        let why = super::read(&folder, false, Some(&LANGUAGES)).err().unwrap();
        assert!(
            why.starts_with("8 problem(s) in the Markdown of content:\n"),
            "{why}"
        );
        for problem in [
            "content/JA/: the folder of a language is named with its tag as the site declares it: rename it content/ja/",
            "content/guide/: on a site with languages, a folder at the root of a folder of Markdown is the folder of one of its languages (en/, ja/, ar/), and guide is not one. Move it into the folder of its language (content/en/guide/)",
            "content/index.md: on a site with languages, the pages of a folder of Markdown are in a folder per language. Move the file into the folder of its language (content/en/index.md)",
            "content/notes.txt: only Markdown files (.md) are read in this folder",
            "content/en/style.css: layout.html and style.css are read at the folder's root only (content/style.css), for the pages of all its languages",
            "content/ar/index.md:3: the link only.md is to only.md, which is not in ar (en has it): a relative link is to a page of the same language. Link to the page in another language with its URL (/docs/only/)",
            "content/ar/index.md:3: the link ../en/index.md leaves the folder of ar: a relative link is to a page of the same language",
            "content/ar/index.md:3: the link none.md is to none.md, and the folder has no such file",
        ] {
            assert!(why.contains(&format!("\n  {problem}")), "{problem}\n{why}");
        }
        // The same folder on a site without languages: its folders are folders of pages
        std::fs::remove_file(dir.join("content/notes.txt")).unwrap();
        std::fs::remove_file(dir.join("content/en/style.css")).unwrap();
        std::fs::write(dir.join("content/ar/index.md"), "# Ar\n").unwrap();
        let urls: Vec<String> = super::read(&folder, false, None)
            .unwrap()
            .pages
            .iter()
            .map(|page| page.url().to_string())
            .collect();
        assert_eq!(
            urls,
            [
                "/docs/",
                "/docs/JA/",
                "/docs/ar/",
                "/docs/en/",
                "/docs/en/only/",
                "/docs/guide/setup/",
                "/docs/ja/only/"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// {hermet:lang} and {hermet:dir} in the <html> of a layout.html write the language of each page, on a site with
    /// languages only
    #[test]
    fn a_layout_writes_the_language_of_each_page() {
        let dir = temp("layout-languages");
        let layout = "<!doctype html>\n<html lang=\"{hermet:lang}\" dir=\"{hermet:dir}\">\n<head>\n<title>{title}</title>\n{hermet:head}\n</head>\n<body>\n{body}\n</body>\n</html>\n";
        let folder = folder_of(
            &dir,
            "content",
            &[
                ("layout.html", layout),
                ("en/index.md", "# Docs\n"),
                ("ar/index.md", "# وثائق\n"),
            ],
        );
        let read = super::read(&folder, true, Some(&LANGUAGES)).unwrap();
        let html: Vec<String> = read
            .pages
            .iter()
            .map(|page| crate::with_head(Some(""), || crate::Template::to_html(&super::page(page))))
            .collect();
        assert!(
            html[0].starts_with("<!doctype html>\n<html lang=\"en\" dir=\"ltr\">\n"),
            "{}",
            html[0]
        );
        assert!(
            html[1].starts_with("<!doctype html>\n<html lang=\"ar\" dir=\"rtl\">\n"),
            "{}",
            html[1]
        );
        let plain = folder_of(
            &dir,
            "plain",
            &[("layout.html", layout), ("index.md", "# Docs\n")],
        );
        let why = super::read(&plain, true, None).err().unwrap();
        assert!(why.contains("\n  plain/layout.html:2: {hermet:lang} and {hermet:dir} are values of layout.html on a site with languages (App::locales) only"), "{why}");
        // The standard layout on a site with languages marks the English skip link with lang="en"
        let standard = folder_of(
            &dir,
            "standard",
            &[("en/index.md", "# Docs\n"), ("ar/index.md", "# وثائق\n")],
        );
        let read = super::read(&standard, true, Some(&LANGUAGES)).unwrap();
        let ar = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(&read.pages[1]))
        });
        assert!(
            ar.starts_with("<!doctype html>\n<html lang=\"ar\" dir=\"rtl\">\n"),
            "{ar}"
        );
        assert!(ar.contains("<a class=\"md-skip-link\" href=\"#md-content\" lang=\"en\">Skip to main content</a>"), "{ar}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Hermet's own layout and CSS pass what a site's files are checked with
    #[test]
    fn the_standard_layout_and_css_pass_the_checks_of_a_folder() {
        assert!(hermet_syntax::markdown_layout::parse(
            "hermet/markdown/layout.html",
            super::read::STANDARD_LAYOUT
        )
        .is_ok_and(|layout| layout.css.is_empty()));
        assert_eq!(
            hermet_syntax::css::check_folder(super::read::STANDARD_CSS),
            Ok(())
        );
        // Every rule of the standard CSS has no specificity: a selector of the site wins over it in the same layer too
        let css = hermet_syntax::css::minify(super::read::STANDARD_CSS);
        let rules = css.replace("@media (min-width:64rem){", "");
        for rule in rules.split('}').filter(|rule| !rule.trim().is_empty()) {
            assert!(rule.trim_start().starts_with(":where("), "{rule}");
        }
    }

    /// Localized `{nav}` and `{pagination}` labels via `Markdown::labels`, and automatic `lang="en"` fallback with
    /// descendant `lang` resets on non-English layouts (WCAG 2.2 SC 3.1.2 / Technique H58)
    #[test]
    fn localized_labels_and_english_lang_fallback() {
        let dir = temp("labels");
        let layout = |html_tag: &str| {
            format!(
                "<!doctype html>\n{html_tag}\n<head>\n<title>{{title}}</title>\n{{hermet:head}}\n</head>\n<body>\n{{nav}}\n<main>{{body}}</main>\n{{pagination}}\n</body>\n</html>\n"
            )
        };
        let pages = [
            ("index.md", "+++\norder = 1\n+++\n# はじめに\n"),
            ("guide/setup.md", "+++\norder = 2\n+++\n# 準備\n"),
            ("next.md", "+++\norder = 3\n+++\n# 次へ\n"),
        ];
        let render_middle = |folder: &super::Markdown| {
            let read = super::read(folder, true, None).unwrap();
            let middle = read
                .pages
                .iter()
                .find(|p| p.url() == "/guide/setup/")
                .unwrap();
            crate::with_head(Some(""), || crate::Template::to_html(&super::page(middle)))
        };

        // 1. Non-English layout with default English labels: lang="en" on <nav> and <span>, lang="ja" on top-level <ul> and <a>
        let ja_default = folder_of(
            &dir,
            "ja-default",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang=\"ja\">")),
            ],
        );
        let html = render_middle(&ja_default);
        assert!(
            html.contains(concat!(
                "<nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ja\">\n",
                "<li><a href=\"/\">はじめに</a></li>\n",
                "<li><a href=\"/next/\">次へ</a></li>\n",
                "<li><span>guide</span>\n<ul>\n<li><a href=\"/guide/setup/\" aria-current=\"page\">準備</a></li>\n</ul>\n</li>\n",
                "</ul>\n</nav>"
            )),
            "{html}"
        );
        assert!(
            html.contains(concat!(
                "<nav class=\"md-pagination\" lang=\"en\" aria-label=\"Previous and next\">\n",
                "<a href=\"/next/\" rel=\"prev\" lang=\"ja\"><span lang=\"en\">Previous</span> 次へ</a>\n",
                "</nav>"
            )),
            "{html}"
        );
        // Check a middle page that has both prev and next links
        let read = super::read(&ja_default, true, None).unwrap();
        let next_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
        let next_html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(next_page))
        });
        assert!(
            next_html.contains(concat!(
                "<nav class=\"md-pagination\" lang=\"en\" aria-label=\"Previous and next\">\n",
                "<a href=\"/\" rel=\"prev\" lang=\"ja\"><span lang=\"en\">Previous</span> はじめに</a>\n",
                "<a href=\"/guide/setup/\" rel=\"next\" lang=\"ja\"><span lang=\"en\">Next</span> 準備</a>\n",
                "</nav>"
            )),
            "{next_html}"
        );

        // 2. Non-English layout with custom Japanese labels: no lang="en" and no descendant lang resets
        let ja_custom = folder_of(
            &dir,
            "ja-custom",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang=\"ja\">")),
            ],
        )
        .labels(
            super::Labels::new()
                .nav("ページ一覧")
                .pagination("前後のページ")
                .previous("前へ")
                .next("次へ"),
        );
        let read = super::read(&ja_custom, true, None).unwrap();
        let next_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
        let custom_html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(next_page))
        });
        assert!(
            custom_html.contains("<nav class=\"md-nav\" aria-label=\"ページ一覧\">\n<ul>\n"),
            "{custom_html}"
        );
        assert!(
            custom_html.contains(concat!(
                "<nav class=\"md-pagination\" aria-label=\"前後のページ\">\n",
                "<a href=\"/\" rel=\"prev\"><span>前へ</span> はじめに</a>\n",
                "<a href=\"/guide/setup/\" rel=\"next\"><span>次へ</span> 準備</a>\n",
                "</nav>"
            )),
            "{custom_html}"
        );
        assert!(
            !custom_html.contains("lang=\"en\"")
                && !custom_html.contains("<ul lang=")
                && !custom_html.contains("rel=\"prev\" lang="),
            "{custom_html}"
        );

        // 3. Special characters in custom labels are escaped
        let escaped = folder_of(
            &dir,
            "ja-escaped",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang=\"ja\">")),
            ],
        )
        .labels(
            super::Labels::new()
                .nav("Pages & \"docs\"")
                .pagination("<Prev & Next>")
                .previous("<Prev &")
                .next("Next>"),
        );
        let read = super::read(&escaped, true, None).unwrap();
        let next_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
        let escaped_html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(next_page))
        });
        assert!(
            escaped_html
                .contains("<nav class=\"md-nav\" aria-label=\"Pages &amp; &quot;docs&quot;\">\n"),
            "{escaped_html}"
        );
        assert!(
            escaped_html
                .contains("<nav class=\"md-pagination\" aria-label=\"&lt;Prev &amp; Next&gt;\">\n"),
            "{escaped_html}"
        );
        assert!(
            escaped_html.contains("<span>&lt;Prev &amp;</span> はじめに</a>"),
            "{escaped_html}"
        );
        assert!(
            escaped_html.contains("<span>Next&gt;</span> 準備</a>"),
            "{escaped_html}"
        );

        // 4. English regional tags (en-GB, EN-us) count as English: unchanged output with no extra lang attributes
        for (name, tag) in [
            ("en-gb", "<html lang=\"en-GB\">"),
            ("en-us", "<html lang=\"EN-us\">"),
        ] {
            let en = folder_of(
                &dir,
                name,
                &[pages[0], pages[1], pages[2], ("layout.html", &layout(tag))],
            );
            let read = super::read(&en, true, None).unwrap();
            let next_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
            let en_html = crate::with_head(Some(""), || {
                crate::Template::to_html(&super::page(next_page))
            });
            assert!(
                en_html.contains("<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n"),
                "{name}: {en_html}"
            );
            assert!(
                en_html.contains(concat!(
                    "<nav class=\"md-pagination\" aria-label=\"Previous and next\">\n",
                    "<a href=\"/\" rel=\"prev\"><span>Previous</span> はじめに</a>\n",
                    "<a href=\"/guide/setup/\" rel=\"next\"><span>Next</span> 準備</a>\n",
                    "</nav>"
                )),
                "{name}: {en_html}"
            );
        }

        // 5. Missing or empty <html lang>: skip <nav lang="en"> and descendant resets, but still tag <span>Previous</span>/<span>Next</span>
        for (name, tag) in [("no-lang", "<html>"), ("empty-lang", "<html lang=\"\">")] {
            let unknown = folder_of(
                &dir,
                name,
                &[pages[0], pages[1], pages[2], ("layout.html", &layout(tag))],
            );
            let read = super::read(&unknown, true, None).unwrap();
            let next_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
            let u_html = crate::with_head(Some(""), || {
                crate::Template::to_html(&super::page(next_page))
            });
            assert!(
                u_html.contains("<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n"),
                "{name}: {u_html}"
            );
            assert!(
                u_html.contains(concat!(
                    "<nav class=\"md-pagination\" aria-label=\"Previous and next\">\n",
                    "<a href=\"/\" rel=\"prev\"><span lang=\"en\">Previous</span> はじめに</a>\n",
                    "<a href=\"/guide/setup/\" rel=\"next\"><span lang=\"en\">Next</span> 準備</a>\n",
                    "</nav>"
                )),
                "{name}: {u_html}"
            );
        }

        // 6. page_lang is attribute-escaped when emitted on descendants
        let quoted = folder_of(
            &dir,
            "quoted-lang",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang='ja\"x'>")),
            ],
        );
        let q_html = render_middle(&quoted);
        assert!(q_html.contains("<ul lang=\"ja&quot;x\">\n"), "{q_html}");
        assert!(
            q_html.contains("rel=\"prev\" lang=\"ja&quot;x\"><span lang=\"en\">Previous</span>"),
            "{q_html}"
        );

        // 7. Partial translation on a middle page: only `next` overridden on a Japanese layout.
        //    Unchanged English defaults ("Pages", "Previous and next", "Previous") keep lang="en",
        //    overridden "次へ" has no lang="en", and all article titles stay in Japanese (lang="ja").
        let ja_partial_next = folder_of(
            &dir,
            "ja-partial-next",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang=\"ja\">")),
            ],
        )
        .labels(super::Labels::new().next("次へ"));
        let read = super::read(&ja_partial_next, true, None).unwrap();
        let middle_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
        let partial_html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(middle_page))
        });
        assert!(
            partial_html.contains(concat!(
                "<nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ja\">\n",
                "<li><a href=\"/\">はじめに</a></li>\n",
                "<li><a href=\"/next/\" aria-current=\"page\">次へ</a></li>\n",
                "<li><span>guide</span>\n<ul>\n<li><a href=\"/guide/setup/\">準備</a></li>\n</ul>\n</li>\n",
                "</ul>\n</nav>"
            )),
            "{partial_html}"
        );
        assert!(
            partial_html.contains(concat!(
                "<nav class=\"md-pagination\" lang=\"en\" aria-label=\"Previous and next\">\n",
                "<a href=\"/\" rel=\"prev\" lang=\"ja\"><span lang=\"en\">Previous</span> はじめに</a>\n",
                "<a href=\"/guide/setup/\" rel=\"next\" lang=\"ja\"><span>次へ</span> 準備</a>\n",
                "</nav>"
            )),
            "{partial_html}"
        );

        // 8. Partial translation with only `pagination` overridden: no lang="en" on <nav class="md-pagination">
        //    and no lang="ja" reset on <a>, while "Pages", "Previous", and "Next" still get lang="en".
        let ja_partial_pag = folder_of(
            &dir,
            "ja-partial-pag",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang=\"ja\">")),
            ],
        )
        .labels(super::Labels::new().pagination("前後のページ"));
        let read = super::read(&ja_partial_pag, true, None).unwrap();
        let middle_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
        let pag_html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(middle_page))
        });
        assert!(
            pag_html.contains(
                "<nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ja\">\n"
            ),
            "{pag_html}"
        );
        assert!(
            pag_html.contains(concat!(
                "<nav class=\"md-pagination\" aria-label=\"前後のページ\">\n",
                "<a href=\"/\" rel=\"prev\"><span lang=\"en\">Previous</span> はじめに</a>\n",
                "<a href=\"/guide/setup/\" rel=\"next\"><span lang=\"en\">Next</span> 準備</a>\n",
                "</nav>"
            )),
            "{pag_html}"
        );

        // 9. Explicit setter with text matching the English string (e.g. French "Pages") is treated as localized, not English
        let fr_pages = folder_of(
            &dir,
            "fr-pages",
            &[
                pages[0],
                pages[1],
                pages[2],
                ("layout.html", &layout("<html lang=\"fr\">")),
            ],
        )
        .labels(
            super::Labels::new()
                .nav("Pages")
                .pagination("Précédent et suivant")
                .previous("Précédent")
                .next("Suivant"),
        );
        let read = super::read(&fr_pages, true, None).unwrap();
        let middle_page = read.pages.iter().find(|p| p.url() == "/next/").unwrap();
        let fr_html = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(middle_page))
        });
        assert!(
            fr_html.contains("<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n"),
            "{fr_html}"
        );
        assert!(!fr_html.contains("lang=\"en\""), "{fr_html}");

        // 10. .labels() on a folder with a page function of the site's own warns
        let unused = super::read(&ja_custom, false, None).unwrap();
        assert!(
            unused.warnings.iter().any(
                |w| w.contains(".labels() is not used") && w.contains("hermet::markdown::page")
            ),
            "{:?}",
            unused.warnings
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Multi-language folder with `.labels(|lang| match lang { ... })`: each language receives its own labels,
    /// and a language returning `Labels::ENGLISH` on a non-English page still gets `lang="en"` fallback.
    #[test]
    fn per_language_labels_on_multi_language_folder() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Lang {
            En,
            Ja,
            Ar,
        }
        impl crate::Locale for Lang {
            const ALL: &'static [Self] = &[Lang::En, Lang::Ja, Lang::Ar];
            const DEFAULT: Self = Lang::En;
            fn tag(self) -> &'static str {
                match self {
                    Lang::En => "en",
                    Lang::Ja => "ja",
                    Lang::Ar => "ar",
                }
            }
            fn prefix(self) -> Option<crate::Prefix> {
                const JA: crate::Prefix = crate::Prefix::new("ja");
                const AR: crate::Prefix = crate::Prefix::new("ar");
                match self {
                    Lang::En => None,
                    Lang::Ja => Some(JA),
                    Lang::Ar => Some(AR),
                }
            }
            fn dir(self) -> crate::Dir {
                match self {
                    Lang::Ar => crate::Dir::Rtl,
                    Lang::En | Lang::Ja => crate::Dir::Ltr,
                }
            }
        }

        let dir = temp("labels-multi");
        let langs = [
            super::FolderLanguage {
                index: 0,
                tag: "en",
                dir: "ltr",
                prefix: None,
                default: true,
            },
            super::FolderLanguage {
                index: 1,
                tag: "ja",
                dir: "ltr",
                prefix: Some("ja"),
                default: false,
            },
            super::FolderLanguage {
                index: 2,
                tag: "ar",
                dir: "rtl",
                prefix: Some("ar"),
                default: false,
            },
        ];
        let files = [
            ("en/index.md", "+++\norder = 1\n+++\n# Docs\n"),
            ("en/setup.md", "+++\norder = 2\n+++\n# Setup\n"),
            ("ja/index.md", "+++\norder = 1\n+++\n# ドキュメント\n"),
            ("ja/setup.md", "+++\norder = 2\n+++\n# 準備\n"),
            ("ar/index.md", "+++\norder = 1\n+++\n# المستندات\n"),
            ("ar/setup.md", "+++\norder = 2\n+++\n# الإعداد\n"),
        ];

        // 1. All three languages localized via exhaustive match
        let folder = folder_of(&dir, "all-localized", &files)
            .at("/docs/")
            .labels(|lang| match lang {
                Lang::En => super::Labels::ENGLISH,
                Lang::Ja => super::Labels::new()
                    .nav("ページ一覧")
                    .pagination("前後のページ")
                    .previous("前へ")
                    .next("次へ"),
                Lang::Ar => super::Labels::new()
                    .nav("الصفحات")
                    .pagination("السابق والتالي")
                    .previous("السابق")
                    .next("التالي"),
            });
        let read = super::read(&folder, true, Some(&langs)).unwrap();
        let render = |url: &str| {
            let p = read.pages.iter().find(|p| p.url() == url).unwrap();
            crate::with_head(Some(""), || crate::Template::to_html(&super::page(p)))
        };

        let en = render("/docs/setup/");
        assert!(en.contains("<html lang=\"en\" dir=\"ltr\">"), "{en}");
        assert!(
            en.contains("<nav class=\"md-nav\" aria-label=\"Pages\">\n<ul>\n"),
            "{en}"
        );
        assert!(en.contains("<nav class=\"md-pagination\" aria-label=\"Previous and next\">\n<a href=\"/docs/\" rel=\"prev\"><span>Previous</span> Docs</a>\n</nav>"), "{en}");

        let ja = render("/ja/docs/setup/");
        assert!(ja.contains("<html lang=\"ja\" dir=\"ltr\">"), "{ja}");
        assert!(
            ja.contains("<nav class=\"md-nav\" aria-label=\"ページ一覧\">\n<ul>\n"),
            "{ja}"
        );
        assert!(ja.contains("<nav class=\"md-pagination\" aria-label=\"前後のページ\">\n<a href=\"/ja/docs/\" rel=\"prev\"><span>前へ</span> ドキュメント</a>\n</nav>"), "{ja}");
        assert!(
            ja.contains(r##"<a class="md-skip-link" href="#md-content" lang="en">"##),
            "{ja}"
        );
        assert_eq!(ja.match_indices("lang=\"en\"").count(), 1, "{ja}");

        let ar = render("/ar/docs/setup/");
        assert!(ar.contains("<html lang=\"ar\" dir=\"rtl\">"), "{ar}");
        assert!(
            ar.contains("<nav class=\"md-nav\" aria-label=\"الصفحات\">\n<ul>\n"),
            "{ar}"
        );
        assert!(ar.contains("<nav class=\"md-pagination\" aria-label=\"السابق والتالي\">\n<a href=\"/ar/docs/\" rel=\"prev\"><span>السابق</span> المستندات</a>\n</nav>"), "{ar}");
        assert!(
            ar.contains(r##"<a class="md-skip-link" href="#md-content" lang="en">"##),
            "{ar}"
        );
        assert_eq!(ar.match_indices("lang=\"en\"").count(), 1, "{ar}");

        // 2. Returning Labels::ENGLISH for a non-English language still emits lang="en" fallback on that language alone
        let partial = folder_of(&dir, "partial-localized", &files)
            .at("/docs/")
            .labels(|lang| match lang {
                Lang::En => super::Labels::ENGLISH,
                Lang::Ja => super::Labels::new()
                    .nav("ページ一覧")
                    .pagination("前後のページ")
                    .previous("前へ")
                    .next("次へ"),
                Lang::Ar => super::Labels::ENGLISH,
            });
        let read = super::read(&partial, true, Some(&langs)).unwrap();
        let ar_fallback = crate::with_head(Some(""), || {
            crate::Template::to_html(&super::page(
                read.pages
                    .iter()
                    .find(|p| p.url() == "/ar/docs/setup/")
                    .unwrap(),
            ))
        });
        assert!(
            ar_fallback.contains(
                "<nav class=\"md-nav\" lang=\"en\" aria-label=\"Pages\">\n<ul lang=\"ar\">\n"
            ),
            "{ar_fallback}"
        );
        assert!(ar_fallback.contains("<nav class=\"md-pagination\" lang=\"en\" aria-label=\"Previous and next\">\n<a href=\"/ar/docs/\" rel=\"prev\" lang=\"ar\"><span lang=\"en\">Previous</span> المستندات</a>\n</nav>"), "{ar_fallback}");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Multiple Markdown folders under one site root with custom layout CSS and `<script>` blocks scan the site
    /// templates lazily and only once per site root.
    #[test]
    fn site_scan_cache_scans_site_root_once_across_folders() {
        let dir = temp("site-scan-cache");
        for (file, text) in [
            ("src/global.css", ".global-box { color: black; }\n@keyframes global-spin { from { opacity: 0; } to { opacity: 1; } }\n"),
            ("src/pages/home.html", "<!doctype html><html><head><title>Home</title></head><body><div class=\"home-card\">hi</div></body></html>\n<style>\n.home-card { color: red; }\n@keyframes page-fade { from { opacity: 0; } to { opacity: 1; } }\n</style>\n"),
            ("src/components/menu.html", "<x-menu class=\"menu\"><slot></slot></x-menu>\n<style>\n.menu { display: flex; }\n@keyframes comp-slide { from { opacity: 0; } to { opacity: 1; } }\n</style>\n<script for=\"x-menu\">customElements.define(\"x-menu\", class extends HTMLElement {});</script>\n"),
            ("src/modules/helper.js", "export const ok = 1;\n"),
        ] {
            let full = dir.join(file);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }

        let mut cache = super::SiteScanCache::default();

        // A folder that needs neither CSS name checks nor layout script checks does not trigger a site scan
        let plain = folder_of(&dir, "plain", &[("index.md", "# Plain\n")]).at("/plain/");
        assert!(super::read_with_cache(&plain, true, None, &mut cache).is_ok());
        assert_eq!(cache.scans(), 0);

        // Multiple folders under the same site root with custom layout CSS, style.css keyframes, and <script> blocks
        // scan the site templates only once.
        let layout_for = |cls: &str, kf: &str, el: &str| {
            format!(
                "<!doctype html><html><head><title>{{title}}</title>{{hermet:head}}</head><body><main class=\"{cls}\">{{body}}</main></body></html>\n\
<style>\n.{cls} {{ color: blue; }}\n@keyframes {kf} {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}\n</style>\n\
<script for=\"{el}\">customElements.define(\"{el}\", class extends HTMLElement {{}});</script>\n"
            )
        };
        let f1 = folder_of(
            &dir,
            "sec1",
            &[
                ("index.md", "# One\n"),
                ("layout.html", &layout_for("sec1", "kf-one", "x-one")),
                (
                    "style.css",
                    "@keyframes s-one { from { opacity: 0; } to { opacity: 1; } }\n",
                ),
            ],
        )
        .at("/sec1/");
        let f2 = folder_of(
            &dir,
            "sec2",
            &[
                ("index.md", "# Two\n"),
                ("layout.html", &layout_for("sec2", "kf-two", "x-two")),
                (
                    "style.css",
                    "@keyframes s-two { from { opacity: 0; } to { opacity: 1; } }\n",
                ),
            ],
        )
        .at("/sec2/");
        let f3 = folder_of(
            &dir,
            "sec3",
            &[
                ("index.md", "# Three\n"),
                ("layout.html", &layout_for("sec3", "kf-three", "x-three")),
            ],
        )
        .at("/sec3/");
        assert!(super::read_with_cache(&f1, true, None, &mut cache).is_ok());
        assert_eq!(cache.scans(), 1);
        assert!(super::read_with_cache(&f2, true, None, &mut cache).is_ok());
        assert_eq!(cache.scans(), 1);
        assert!(super::read_with_cache(&f3, true, None, &mut cache).is_ok());
        assert_eq!(cache.scans(), 1);

        // Validation against cached site templates still reports CSS class, @keyframes, and <script for="..."> conflicts
        let bad = folder_of(
            &dir,
            "bad",
            &[
                ("index.md", "# Bad\n"),
                (
                    "layout.html",
                    &layout_for("global-box", "page-fade", "x-menu"),
                ),
                (
                    "style.css",
                    "@keyframes comp-slide { from { opacity: 0; } to { opacity: 1; } }\n",
                ),
            ],
        )
        .at("/bad/");
        let why = super::read_with_cache(&bad, true, None, &mut cache)
            .err()
            .unwrap();
        assert_eq!(cache.scans(), 1);
        assert!(why.contains("bad/layout.html: the local class .global-box has the same name as a class in global.css"), "{why}");
        assert!(
            why.contains(
                "bad/layout.html: @keyframes page-fade has the same name as one in pages/home.html"
            ),
            "{why}"
        );
        assert!(why.contains("bad/style.css: @keyframes comp-slide has the same name as one in components/menu.html"), "{why}");
        assert!(why.contains("bad/layout.html:6: for=\"x-menu\" is also on the <script> of src/components/menu.html"), "{why}");

        // A different site root gets its own cache entry
        let other_dir = temp("site-scan-cache-other");
        let other = folder_of(
            &other_dir,
            "sec",
            &[
                ("index.md", "# Other\n"),
                ("layout.html", &layout_for("other", "kf-other", "x-other")),
            ],
        )
        .at("/other/");
        assert!(super::read_with_cache(&other, true, None, &mut cache).is_ok());
        assert_eq!(cache.scans(), 2);

        // End-to-end App::write_prerendered with multiple folders under one site root
        let out = dir.join("out");
        let app = crate::App::new(&WITH_STYLE_SRC)
            .markdown(plain, super::page)
            .markdown(f1, super::page)
            .markdown(f2, super::page)
            .markdown(f3, super::page);
        assert_eq!(
            crate::with_head(Some(""), || app.write_prerendered(&out)),
            Ok(4)
        );
        assert!(out.join("sec1/index.html").exists());
        assert!(out.join("sec2/index.html").exists());
        assert!(out.join("sec3/index.html").exists());

        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&other_dir).unwrap();
    }

    /// Standard::write_pagination resolves previous and next links in `{nav}` order via `order_pos` for
    /// single-page, multi-page, and nested-folder layouts.
    #[test]
    fn standard_pagination_matches_nav_order_for_single_multi_and_nested_folders() {
        let dir = temp("pagination-index");
        let pagination_of = |page: &crate::MarkdownPage| -> Option<String> {
            let html = crate::with_head(Some(""), || crate::Template::to_html(&super::page(page)));
            let start = html.find("<nav class=\"md-pagination\"")?;
            let end = html[start..].find("</nav>")? + "</nav>".len();
            Some(html[start..start + end].to_string())
        };

        // 1. Single-page folder: no pagination element
        let single = folder_of(&dir, "single", &[("index.md", "# Only\n")]).at("/single/");
        let read = super::read(&single, true, None).unwrap();
        assert_eq!(read.pages.len(), 1);
        assert_eq!(pagination_of(&read.pages[0]), None);

        // 2. Multi-page flat folder with mixed `order` and URL sorting
        let multi = folder_of(
            &dir,
            "multi",
            &[
                ("index.md", "# Home\n"),
                ("b.md", "+++\norder = 1\n+++\n# First\n"),
                ("a.md", "+++\norder = 2\n+++\n# Second\n"),
                ("c.md", "# Third\n"),
            ],
        )
        .at("/multi/");
        let read = super::read(&multi, true, None).unwrap();
        // Nav order: index.md (/multi/), b.md (/multi/b/), a.md (/multi/a/), c.md (/multi/c/)
        let expected_multi: &[(&str, Option<&str>, Option<&str>)] = &[
            (
                "/multi/",
                None,
                Some("<a href=\"/multi/b/\" rel=\"next\"><span>Next</span> First</a>"),
            ),
            (
                "/multi/b/",
                Some("<a href=\"/multi/\" rel=\"prev\"><span>Previous</span> Home</a>"),
                Some("<a href=\"/multi/a/\" rel=\"next\"><span>Next</span> Second</a>"),
            ),
            (
                "/multi/a/",
                Some("<a href=\"/multi/b/\" rel=\"prev\"><span>Previous</span> First</a>"),
                Some("<a href=\"/multi/c/\" rel=\"next\"><span>Next</span> Third</a>"),
            ),
            (
                "/multi/c/",
                Some("<a href=\"/multi/a/\" rel=\"prev\"><span>Previous</span> Second</a>"),
                None,
            ),
        ];
        for (url, prev, next) in expected_multi {
            let page = read.pages.iter().find(|p| p.url() == *url).unwrap();
            let nav = pagination_of(page).unwrap();
            match prev {
                Some(link) => assert!(nav.contains(link), "{url}: {nav}"),
                None => assert!(!nav.contains("rel=\"prev\""), "{url}: {nav}"),
            }
            match next {
                Some(link) => assert!(nav.contains(link), "{url}: {nav}"),
                None => assert!(!nav.contains("rel=\"next\""), "{url}: {nav}"),
            }
        }

        // 3. Nested-folder layout: root index, ordered subfolder with index.md, unordered subfolder without index.md,
        // and root page
        let nested = folder_of(
            &dir,
            "nested",
            &[
                ("index.md", "# Docs\n"),
                ("guide/index.md", "+++\norder = 1\n+++\n# Guide\n"),
                ("guide/install.md", "+++\norder = 1\n+++\n# Install\n"),
                ("guide/usage.md", "+++\norder = 2\n+++\n# Usage\n"),
                ("about.md", "# About\n"),
                ("ref/api.md", "# API\n"),
                ("ref/cli.md", "# CLI\n"),
            ],
        )
        .at("/docs/");
        let read = super::read(&nested, true, None).unwrap();
        // Nav order:
        // /docs/ -> /docs/guide/ -> /docs/guide/install/ -> /docs/guide/usage/ -> /docs/about/ -> /docs/ref/api/ -> /docs/ref/cli/
        let nav_order = [
            ("/docs/", "Docs"),
            ("/docs/guide/", "Guide"),
            ("/docs/guide/install/", "Install"),
            ("/docs/guide/usage/", "Usage"),
            ("/docs/about/", "About"),
            ("/docs/ref/api/", "API"),
            ("/docs/ref/cli/", "CLI"),
        ];
        for (i, (url, _)) in nav_order.iter().enumerate() {
            let page = read.pages.iter().find(|p| p.url() == *url).unwrap();
            let nav = pagination_of(page).unwrap();
            if i == 0 {
                assert!(!nav.contains("rel=\"prev\""), "{url}: {nav}");
            } else {
                let (prev_url, prev_title) = nav_order[i - 1];
                let expected = format!(
                    "<a href=\"{prev_url}\" rel=\"prev\"><span>Previous</span> {prev_title}</a>"
                );
                assert!(
                    nav.contains(&expected),
                    "{url}: expected {expected} in {nav}"
                );
            }
            if i + 1 == nav_order.len() {
                assert!(!nav.contains("rel=\"next\""), "{url}: {nav}");
            } else {
                let (next_url, next_title) = nav_order[i + 1];
                let expected = format!(
                    "<a href=\"{next_url}\" rel=\"next\"><span>Next</span> {next_title}</a>"
                );
                assert!(
                    nav.contains(&expected),
                    "{url}: expected {expected} in {nav}"
                );
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Draft files do not retain parsed event streams, while published files parse heading IDs, first H1, and events in
    /// one pass.
    #[test]
    fn parse_body_skips_events_for_drafts() {
        let body = "# Main Title\n\nParagraph with `code`.\n\n## Details\n";
        let (ids_draft, h1_draft, events_draft) = super::read::parse_body(body, false);
        let (ids_pub, h1_pub, events_pub) = super::read::parse_body(body, true);
        assert_eq!(ids_draft, vec!["main-title", "details"]);
        assert_eq!(h1_draft.as_deref(), Some("Main Title"));
        assert!(events_draft.is_empty());
        assert_eq!(ids_pub, ids_draft);
        assert_eq!(h1_pub, h1_draft);
        assert!(!events_pub.is_empty());
    }

    /// Times `App::write_prerendered` on a synthetic multi-folder Markdown site (20 folders with custom `layout.html`
    /// CSS/`<script>` and `style.css`, 60 site templates under `src/`, 500 Markdown pages; 1 warmup + 5 measured runs).
    /// Run with:
    /// `cargo test --locked --release -p hermet --features markdown --lib markdown::tests::multi_folder_prerender_timing -- --ignored --nocapture`
    #[test]
    #[ignore = "manual multi-folder markdown prerender benchmark"]
    fn multi_folder_prerender_timing() {
        use std::time::Instant;

        fn collect_files(
            dir: &std::path::Path,
            root: &std::path::Path,
            out: &mut Vec<(String, Vec<u8>)>,
        ) {
            let mut entries: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    collect_files(&path, root, out);
                } else {
                    let rel = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, std::fs::read(&path).unwrap()));
                }
            }
        }

        let dir = temp("multi-folder-prerender-bench");
        std::fs::create_dir_all(dir.join("src/pages")).unwrap();
        std::fs::create_dir_all(dir.join("src/components")).unwrap();
        std::fs::create_dir_all(dir.join("src/modules")).unwrap();
        std::fs::write(
            dir.join("src/global.css"),
            ".site-global { color: #111; }\n@keyframes site-global-fade { from { opacity: 0; } to { opacity: 1; } }\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/modules/helper.js"), "export const ok = 1;\n").unwrap();

        for i in 0..40 {
            let html = format!(
                "<!doctype html><html><head><title>Page {i}</title></head><body><main class=\"page-{i}\"><h1>Page {i}</h1></main></body></html>\n\
<style>\n.page-{i} {{ padding: 1rem; }}\n@keyframes page-kf-{i} {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}\n</style>\n"
            );
            std::fs::write(dir.join(format!("src/pages/page-{i:02}.html")), html).unwrap();
        }
        for i in 0..20 {
            let html = format!(
                "<x-comp-{i} class=\"comp-{i}\"><slot></slot></x-comp-{i}>\n\
<style>\n.comp-{i} {{ display: block; }}\n@keyframes comp-kf-{i} {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}\n</style>\n\
<script for=\"x-comp-{i}\">customElements.define(\"x-comp-{i}\", class extends HTMLElement {{}});</script>\n"
            );
            std::fs::write(dir.join(format!("src/components/comp-{i:02}.html")), html).unwrap();
        }

        let mut app = crate::App::new(&WITH_STYLE_SRC);
        for f in 0..20 {
            let name = format!("sec{f:02}");
            let layout = format!(
                "<!doctype html><html><head><title>{{title}}</title>{{hermet:head}}</head><body><main class=\"sec-{f}\">{{nav}}{{body}}{{pagination}}</main></body></html>\n\
<style>\n.sec-{f} {{ max-width: 48rem; }}\n@keyframes sec-kf-{f} {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}\n</style>\n\
<script for=\"x-sec-{f}\">customElements.define(\"x-sec-{f}\", class extends HTMLElement {{}});</script>\n"
            );
            let style = format!(
                "@keyframes sec-style-kf-{f} {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}\n"
            );
            let mut owned: Vec<(String, String)> = vec![
                ("layout.html".to_string(), layout),
                ("style.css".to_string(), style),
                ("index.md".to_string(), format!("# Section {f}\n\nOverview of section {f} with `code` and a [first page](p01.md).\n\n## Summary\n\nDetails for section {f}.\n")),
            ];
            for p in 1..25 {
                let next_link = if p < 24 {
                    format!("[next](p{:02}.md)", p + 1)
                } else {
                    "[index](index.md)".to_string()
                };
                let body = format!(
                    "+++\norder = {p}\n+++\n# Section {f} Page {p}\n\n\
Paragraph with `inline_code_{f}_{p}`, **bold**, and {next_link}[^note].\n\n\
## Details\n\n\
| Key | Value |\n| --- | --- |\n| folder | `{f}` |\n| page | `{p}` |\n\n\
### Notes\n\n\
More prose for section {f}, page {p}.\n\n\
[^note]: Footnote for section {f}, page {p}.\n"
                );
                owned.push((format!("p{p:02}.md"), body));
            }
            let refs: Vec<(&str, &str)> = owned
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let at: &'static str = Box::leak(format!("/{name}/").into_boxed_str());
            let folder = folder_of(&dir, &name, &refs).at(at);
            app = app.markdown(folder, super::page);
        }

        let mut runs_ms = Vec::with_capacity(5);
        let mut digest = String::new();
        for run in 0..6 {
            let out = dir.join(format!("out-{run}"));
            let started = Instant::now();
            let count = crate::with_head(Some(""), || app.write_prerendered(&out)).unwrap();
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(count, 500);
            if run == 0 {
                let mut files = Vec::new();
                collect_files(&out, &out, &mut files);
                let mut combined = Vec::new();
                for (rel, bytes) in files {
                    combined.extend_from_slice(rel.as_bytes());
                    combined.push(0);
                    combined.extend_from_slice(&bytes);
                    combined.push(0);
                }
                digest = hermet_syntax::hex(&hermet_syntax::sha256(&combined));
            } else {
                runs_ms.push(elapsed_ms);
            }
            std::fs::remove_dir_all(&out).unwrap();
        }

        let mut sorted = runs_ms.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let median = sorted[sorted.len() / 2];
        let mean = runs_ms.iter().sum::<f64>() / runs_ms.len() as f64;
        eprintln!("multi_folder_prerender_timing (20 folders, 60 site templates, 500 pages): median {median:.2} ms, mean {mean:.2} ms, runs {runs_ms:?}, sha256 {digest}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    pub(super) fn sha(text: &str) -> String {
        hermet_syntax::hex(&hermet_syntax::sha256(text.as_bytes()))
    }
}
