//! What a site with languages adds to Hermet's runtime (Issue #302): the routing per language in the Gate and the
//! Shared Renderer, the language of the page being rendered, the site's default language, and what `App::locales` checks.
//! Only with the Cargo feature `locales`: the Worker of a site without it has none of this.

use super::*;

/// The language type of a page marked `.unlocalized()`: one page, at its path only, on a site with languages. `Lc` is
/// the language type its `load` reads ([`NoLocale`] for one that reads none), still checked against the site's: the
/// `load` receives the site's default language. A site does not write it.
pub struct Unlocalized<Lc = NoLocale> {
    _no_value: PhantomData<fn() -> Lc>,
}

/// The language type of a page given its languages (`.only_in(…)`): it is in some of the languages of `L`. Apart from
/// `L` itself, so that such a page cannot be marked `.unlocalized()` as well. A site does not write it.
pub struct OnlyIn<L> {
    _no_value: PhantomData<fn() -> L>,
}

impl<L: Locale> PageOf<L> for L {}
impl<L: Locale> PageOf<L> for OnlyIn<L> {}
impl<L: Locale> PageOf<L> for Unlocalized<NoLocale> {}
impl<L: Locale> PageOf<L> for Unlocalized<L> {}

/// The pages that languages of type `Self` can be given to (`.only_in(…)`): one that reads no language, one that
/// reads `Self`, and one given languages of `Self` already. The languages are `Self`, not the page: the compiler then
/// reads their type from the list given, not from the page, and a wrong page stops at this error.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`.only_in(…)` with languages of type `{Self}` is not for a page of language type `{Lc}`",
    label = "this page cannot be given these languages",
    note = "a page marked `.unlocalized()` is at its path only, in no language: it does not take `.only_in(…)` as well. Keep one of the two",
    note = "a page whose `load` reads a language takes `.only_in(…)` with languages of that type"
)]
pub trait LangsFor<Lc> {}
impl<L: Locale> LangsFor<NoLocale> for L {}
impl<L: Locale> LangsFor<L> for L {}
impl<L: Locale> LangsFor<OnlyIn<L>> for L {}

/// The pages that can be marked `.unlocalized()`: one whose `load` reads no language, and one whose `load` reads a
/// language (it receives the site's default language). Not one given its languages, nor one marked already.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a page of language type `{Self}` cannot be marked `.unlocalized()`",
    label = "this page is not one that can be at its path only",
    note = "a page given its languages with `.only_in(…)` is in those languages: it is not marked `.unlocalized()` as well. Keep one of the two"
)]
pub trait TakesUnlocalized {}
impl TakesUnlocalized for NoLocale {}
impl<L: Locale> TakesUnlocalized for L {}

/// The language of the page being rendered and its URL, in the context of a page of a site with languages.
#[doc(hidden)]
pub struct Here<L> {
    pub(crate) locale: L,
    pub(crate) url: Url,
    available: std::sync::Arc<Available>,
}

impl<L: Locale> Here<L> {
    /// What `ctx.set_available_languages` keeps for the Shared Renderer. The last call wins.
    pub(crate) fn set_available(&self, languages: &[L]) {
        self.available.set(Said {
            languages: languages
                .iter()
                .map(|l| {
                    (
                        L::ALL
                            .iter()
                            .position(|of_site| of_site == l)
                            .unwrap_or(usize::MAX),
                        l.tag(),
                    )
                })
                .collect(),
            path_refused: |path| L::path(path).err().map(|why| why.to_string()),
            write: crate::runtime::name_languages,
        });
    }
}

/// Where a page's `load` says the languages the page is available in ([`Here::set_available`]). The `load` and the Shared
/// Renderer each hold it, one per call of a `load`. A `Mutex`, and in an `Arc`, so that the contexts of a page that reads
/// no store stay `Send` and `Sync`; nothing ever waits for it.
#[derive(Default)]
pub(crate) struct Available(std::sync::Mutex<Option<Said>>);

/// What a `load` said, with the code that uses it: only a site that calls `set_available_languages` names that code, so
/// the Worker of a site that does not is without it.
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Said {
    /// The index in [`Locale::ALL`] and the tag of each language, as the site gave them
    pub(crate) languages: Vec<(usize, &'static str)>,
    /// Why a path without a language is none ([`Locale::path`])
    pub(crate) path_refused: fn(&str) -> Option<String>,
    write: for<'a> fn(
        crate::runtime::RenderedPage<'a>,
        &Said,
        String,
    ) -> std::result::Result<String, String>,
}

impl Available {
    fn set(&self, said: Said) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(said);
    }

    /// Writes the languages into the page's HTML; as it is for a page whose `load` said none.
    pub(crate) fn write(
        &self,
        page: crate::runtime::RenderedPage,
        html: String,
    ) -> std::result::Result<String, String> {
        let said = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match said {
            Some(said) => (said.write)(page, &said, html),
            None => Ok(html),
        }
    }

    /// What the `load` said, for the tests
    #[cfg(test)]
    pub(crate) fn said(&self) -> Option<Said> {
        self.0.lock().unwrap().clone()
    }
}

impl<L: Locale> SiteLocale for L {
    type Here = Here<L>;
    type Current = L;
    const LOCALIZED: bool = true;
    fn current(lang: IslandLang) -> L {
        // The Gate passes a language of the site's, and the manifest refuses an Island of another type
        lang.and_then(|lang| L::ALL.get(usize::from(lang.index)).copied())
            .unwrap_or(L::DEFAULT)
    }
    fn hooks() -> Option<&'static LocaleHooks> {
        Some(HooksOf::<L>::HOOKS)
    }
    fn login_hooks() -> Option<&'static LoginHooks> {
        Some(HooksOf::<L>::LOGIN)
    }
    fn here() -> Here<L> {
        PAGE.with(|page| match &*page.borrow() {
            Some((locale, path, available)) => Here {
                locale: L::ALL[usize::from(locale.index)],
                url: Url::local(path).unwrap_or_else(|| default_url::<L>()),
                available: available.clone(),
            },
            None => Here {
                locale: L::DEFAULT,
                url: default_url::<L>(),
                available: Default::default(),
            },
        })
    }
}

fn default_url<L: Locale>() -> Url {
    L::DEFAULT.url(&PagePath {
        path: "/".to_string(),
        _locale: PhantomData,
    })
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

    /// The languages in both
    fn and(self, other: PageLangs) -> PageLangs {
        PageLangs([self.0[0] & other.0[0], self.0[1] & other.0[1]])
    }
}

/// The language a page is rendered in, as the Shared Renderer and the templates need it.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLocale {
    pub(crate) index: u8,
    pub(crate) tag: &'static str,
    pub(crate) dir: &'static str,
}

std::thread_local! {
    /// The language and the path of the page whose `load` is being called, and where it says the languages the page is
    /// available in. Set by the Shared Renderer just before it calls the
    /// `load` and put back just after (no `await` between the two): the call reads it before it returns its future.
    static PAGE: std::cell::RefCell<Option<(PageLocale, std::rc::Rc<str>, std::sync::Arc<Available>)>> = const { std::cell::RefCell::new(None) };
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
/// panics. The languages the `load` says the page is available in are not read: static generation knows the languages it
/// writes the page in.
pub(crate) fn with_page(locale: PageLocale, path: &str, f: &mut dyn FnMut()) {
    with_page_saying(locale, path, &Default::default(), f)
}

/// [`with_page`], with where the `load` says the languages the page is available in.
pub(crate) fn with_page_saying(
    locale: PageLocale,
    path: &str,
    available: &std::sync::Arc<Available>,
    f: &mut dyn FnMut(),
) {
    struct Restore(Option<(PageLocale, std::rc::Rc<str>, std::sync::Arc<Available>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            PAGE.with(|page| *page.borrow_mut() = before);
        }
    }
    let _restore = Restore(PAGE.with(|page| {
        page.borrow_mut()
            .replace((locale, std::rc::Rc::from(path), available.clone()))
    }));
    // What the call writes before it returns its future (static generation polls it here, at once) is in the page's
    // language; what it writes later, the Shared Renderer's future writes in it ([`InLanguage`])
    let _rendering = RestoreRendering(RENDERING.with(|rendering| rendering.replace(Some(locale))));
    f();
}

/// The language of the page whose `load` is being called, taken when the call is made: what its template is written
/// with later.
pub(crate) fn page_locale() -> Option<PageLocale> {
    PAGE.with(|page| page.borrow().as_ref().map(|(locale, ..)| *locale))
}

/// Writes a template with `locale` as the language of `{hermet:lang}` and `{hermet:dir}`, and puts back the language
/// that was there, also when the writing panics: a template written inside another is written in its own language,
/// and the outer one goes on in the outer language.
pub(crate) fn render_in<R>(locale: Option<PageLocale>, f: impl FnOnce() -> R) -> R {
    let Some(locale) = locale else { return f() };
    let _restore = RestoreRendering(RENDERING.with(|rendering| rendering.replace(Some(locale))));
    f()
}

/// Puts back the language of the templates being written that was there before, also when what ran panics.
struct RestoreRendering(Option<PageLocale>);

impl Drop for RestoreRendering {
    fn drop(&mut self) {
        RENDERING.with(|rendering| rendering.set(self.0));
    }
}

/// A future whose templates are written in a language: a page's `load`, a Server Island, a form's handler that takes
/// the language. The language is set on each poll and put back when the poll returns (also when it panics), so another
/// request's work polled in between, on the same thread, writes in its own language, and nothing is left set when the
/// future is dropped before it finishes.
///
/// It is what `{hermet:lang}`, `{hermet:dir}` and `{hermet:lang-field}` read in a view rendered by the work itself
/// (`Markup::of`, an Island's view, the page a form shows again). Nothing else reads it: a site's own code gets the
/// language from its context (`ctx.locale()`).
pub(crate) struct InLanguage<'a, T> {
    locale: PageLocale,
    work: std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
}

impl<T> std::future::Future for InLanguage<'_, T> {
    type Output = T;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<T> {
        let _restore =
            RestoreRendering(RENDERING.with(|rendering| rendering.replace(Some(self.locale))));
        self.work.as_mut().poll(cx)
    }
}

/// The work `make` returns, run in `locale`: the call that makes it, and each poll of it ([`InLanguage`]). A handler or
/// an Island may render a view before it returns its future (a closure that renders, then returns `async move { … }`),
/// and that view is in the language too. As it is for none.
pub(crate) fn made_in_language<'a, T: 'a>(
    locale: Option<PageLocale>,
    make: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>> {
    in_language(locale, render_in(locale, make))
}

/// `work` run in `locale` ([`InLanguage`]), or as it is for none.
pub(crate) fn in_language<'a, T: 'a>(
    locale: Option<PageLocale>,
    work: std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>> {
    match locale {
        Some(locale) => Box::pin(InLanguage { locale, work }),
        None => work,
    }
}

/// The language of the templates being written, if any: what a form shows again is in it ([`crate::InvalidPage`]).
pub(crate) fn rendering() -> Option<PageLocale> {
    RENDERING.with(|rendering| rendering.get())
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

/// Runs `f` with `default` as the site's default language, and puts back what was there: the render program, for the
/// pages it writes, and the Gate, for the call that makes a handler's work (`crate::runtime::in_site`).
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
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<T> {
        let _restore = RestoreSite(SITE_DEFAULT.with(|site| site.replace(Some(self.default))));
        self.work.as_mut().poll(cx)
    }
}

#[cfg(test)]
pub(crate) fn site_default_is_empty() -> bool {
    SITE_DEFAULT.with(|site| site.get().is_none())
}

/// The language `{hermet:lang}` and `{hermet:dir}` write: the page's, else the default of the site whose work is
/// running. A site that declares no languages has neither, and its template stops there with the reason. (A page of
/// such a site that writes them stops it before, when the manifest is complete: [`crate::runtime::__erase_app`].)
fn written() -> PageLocale {
    RENDERING.with(|rendering| rendering.get()).or_else(|| SITE_DEFAULT.with(|default| default.get())).unwrap_or_else(|| {
        panic!("a template writes {{hermet:lang}} or {{hermet:dir}}, and the site declares no languages (App::locales): write the language as text (<html lang=\"en\">), or declare the site's languages")
    })
}

/// `{hermet:lang-field}`: the hidden field that sends the language of the page with its form (`hermet-lang`), which a
/// form's handler that takes the language reads (`context::Form<Lang>`). Called by templates.
///
/// Only in a language the work is written in: a page's template, a view its `load` or an Island renders, the page a
/// form taking the language shows again. Not the site's default language: a template written where no language is known
/// (a form's handler that does not take the language) would send the default language, and the visitor would get the
/// answer in another language than the page.
///
/// Where no language is known, the field is written as nothing (its form is then refused, 400), the reason is logged,
/// and the work that wrote it records it ([`Watched`]). It does not stop the Worker: what the record changes is decided
/// where the work's answer is used (`crate::runtime`). The page a form shows again is answered 500, a Server Island
/// fails and keeps its placeholder, and static generation stops. A redirect or an API's answer is left as it is: the
/// handler may already have written something, and a 500 would have the visitor send it again.
#[doc(hidden)]
pub fn __lang_field(out: &mut String) {
    let Some(locale) = rendering() else {
        field_without_language();
        return;
    };
    out.push_str("<input type=\"hidden\" name=\"");
    out.push_str(hermet_syntax::LANG_FIELD);
    out.push_str("\" value=\"");
    crate::escape_attr(locale.tag, out);
    out.push_str("\">");
}

/// Why `{hermet:lang-field}` was written as nothing ([`__lang_field`]).
pub(crate) const FIELD_WITHOUT_LANGUAGE: &str = "a template writes {hermet:lang-field} where no page's language is known, and it is written as nothing: a view written by a form's handler that does not take the language (Form::at), by an API, or by code that is not a page's load or a Server Island. Render it from a page, an Island, or a handler that takes context::Form<Lang>";

std::thread_local! {
    /// Whether the work being run wrote `{hermet:lang-field}` where no language was known. Each work keeps its own
    /// ([`Watched`], [`watched`]): it is put in place when the work runs and taken back when it stops.
    static FIELD_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[inline(never)]
fn field_without_language() {
    #[cfg(target_arch = "wasm32")]
    worker::console_error!("{FIELD_WITHOUT_LANGUAGE}");
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{FIELD_WITHOUT_LANGUAGE}");
    FIELD_REFUSED.with(|refused| refused.set(true));
}

/// Puts back the record of the work that was running, also when what ran panics.
struct RestoreRefused(bool);

impl Drop for RestoreRefused {
    fn drop(&mut self) {
        FIELD_REFUSED.with(|refused| refused.set(self.0));
    }
}

/// Runs `f` with a record of its own, and gives it back with what `f` returns: whether `f` wrote `{hermet:lang-field}`
/// where no language was known. What was recorded around it is put back as it was.
pub(crate) fn watched<R>(f: impl FnOnce() -> R) -> (R, bool) {
    let _restore = RestoreRefused(FIELD_REFUSED.with(|refused| refused.replace(false)));
    let value = f();
    (value, FIELD_REFUSED.with(|refused| refused.get()))
}

/// A work that keeps its own record of `{hermet:lang-field}` written where no language was known, from the call that
/// made it ([`watch`]) to its end: put in place on each poll and taken back when the poll returns, so what one work
/// wrote before an await is still there after it, and another request's work polled in between neither sees it nor adds
/// to it. A work run inside it keeps its own as well. Its output is the work's, and whether it wrote the field so.
pub(crate) struct Watched<'a, T> {
    work: std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
    refused: bool,
}

impl<T> std::future::Future for Watched<'_, T> {
    type Output = (T, bool);
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<(T, bool)> {
        let this = self.get_mut();
        let _restore = RestoreRefused(FIELD_REFUSED.with(|refused| refused.replace(this.refused)));
        let poll = this.work.as_mut().poll(cx);
        this.refused = FIELD_REFUSED.with(|refused| refused.get());
        poll.map(|value| (value, this.refused))
    }
}

/// What was recorded outside any work, taken: a render program writes its pages outside works
/// ([`crate::prerender::write_prerendered`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn take_recorded() -> bool {
    FIELD_REFUSED.with(|refused| refused.replace(false))
}

/// The work `make` returns, with its own record ([`Watched`]): what the call that makes it writes is in it too.
pub(crate) fn watch<'a, T: 'a>(
    make: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>,
) -> Watched<'a, T> {
    let (work, refused) = watched(make);
    Watched { work, refused }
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

/// What the Gate and the Shared Renderer find at a path without its language: a page and its languages, something that is not
/// a page (a text or a file of `Api::get`), or nothing.
pub(crate) enum Found<T = ()> {
    Page(PageLangs, T),
    /// A page generated from a list, on a site with a prefix on every language: its path without a language is
    /// redirected only to a language its URL was written in ([`written_in`])
    Listed(PageLangs, T),
    /// No route, under where a folder of Markdown is served: on a site with a prefix on every language, redirected as
    /// a page generated from a list is, to a language the folder has the page in
    #[cfg(feature = "markdown")]
    Folder,
    Other(T),
    Nothing,
}

/// Where a request goes on a site with languages.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Routed<'a, T = ()> {
    /// A matched route at the path without its language prefix, with its matched payload and optional page locale
    Matched(&'a str, T, Option<PageLocale>),
    /// No route matched at an unprefixed path (falls through to 405/404 in the Gate)
    Unmatched(&'a str),
    NotFound,
    /// The page in one of its languages: a path without a language on a site with a prefix on every language
    Redirect(String),
    /// The record of the languages the URLs of a list were written in is missing or broken: an error, and not a page
    /// with no translation
    Broken(String),
}

/// What a site with languages adds to the Gate and the Shared Renderer. `App::locales` puts it in the manifest; a manifest
/// without languages has none, and none of this code is in its Worker.
#[doc(hidden)]
pub struct LocaleHooks {
    /// Resolves a GET path in one pass (matching routes at most once), reading `Accept-Language` lazily only when an
    /// unprefixed route on a site with a prefix on every language needs language negotiation.
    pub(crate) resolve_get: for<'a> fn(
        &'a crate::App,
        &str,
        Option<&mut dyn FnMut() -> worker::Result<Option<String>>>,
    ) -> worker::Result<crate::runtime::ResolvedGet<'a>>,
    /// The key of a page kept across deploys, with what the declaration decides (`fingerprint`)
    pub(crate) kept_html_key: fn(&str) -> String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) with_page: fn(PageLocale, &str, &mut dyn FnMut()),
    /// The site's default language: the render program writes a generated page in it, and a handler's work runs in it
    /// (`crate::runtime::in_site`)
    pub(crate) default_locale: fn() -> PageLocale,
    /// The tag of the language whose prefix is this first segment of a path, compared ignoring case
    pub(crate) prefix_of: fn(&str) -> Option<&'static str>,
    /// The prefix of the language at this index of `Locale::ALL`, if it has one
    pub(crate) prefix_at: fn(usize) -> Option<&'static str>,
    pub(crate) count: fn() -> usize,
    /// The language at this index of `Locale::ALL` (the render program writes a page in the language of its URL)
    pub(crate) locale_at: fn(usize) -> PageLocale,
}

/// What a login flow or a login page on a site with languages adds ([`crate::SiteLocale::login_hooks`]): read only by
/// `App::guest_redirect` and `App::email_login`, so a site that calls neither does not have it in its Worker.
#[doc(hidden)]
pub struct LoginHooks {
    /// The URL of a page generated from a list, at this path without a language, in the language at this index when it
    /// was written in it, else in the default language, else in the first it was written in, in the order of
    /// `Locale::ALL`: that language exactly, and not another region of it as `Accept-Language` would choose. `None` when
    /// the record has it in no language, or the Worker's record cannot be read
    pub(crate) listed_url: fn(&str, PageLangs, usize) -> Option<String>,
}

pub(crate) struct HooksOf<L>(PhantomData<L>);

impl<L: Locale> HooksOf<L> {
    pub(crate) const HOOKS: &'static LocaleHooks = &LocaleHooks {
        resolve_get: |app, path, mut accept| {
            let mut read_accept = || match accept.as_deref_mut() {
                Some(read) => read(),
                None => Ok(None),
            };
            let routed = route_lazy::<L, _, worker::Error>(
                path,
                &|p| crate::runtime::found_at::<L>(app, p),
                &mut read_accept,
            )?;
            Ok(match routed {
                Routed::Matched(_, (route, params), locale) => {
                    crate::runtime::ResolvedGet::Matched(route, params, locale)
                }
                Routed::Unmatched(_) => crate::runtime::ResolvedGet::Unmatched,
                Routed::NotFound => crate::runtime::ResolvedGet::LocaleNotFound,
                Routed::Redirect(to) => crate::runtime::ResolvedGet::Redirect(to),
                Routed::Broken(why) => crate::runtime::ResolvedGet::Broken(why),
            })
        },
        kept_html_key: |html_key| format!("{html_key}-{}", fingerprint::<L>()),
        with_page,
        default_locale: || locale_of::<L>(default_index::<L>()),
        prefix_of: prefix_of::<L>,
        prefix_at: |index| L::ALL.get(index).and_then(|l| l.prefix()).map(|p| p.0),
        count: || L::ALL.len(),
        locale_at: locale_of::<L>,
    };

    pub(crate) const LOGIN: &'static LoginHooks = &LoginHooks {
        listed_url: |path, langs, index| match listed_by::<L, ()>(path, langs, |written| {
            [index, default_index::<L>()]
                .into_iter()
                .chain(0..L::ALL.len())
                .find(|i| written.has(*i))
        }) {
            Routed::Redirect(url) => Some(url),
            _ => None,
        },
    };
}

/// A language of the site as the templates write it.
pub(crate) fn locale_index<L: Locale>(locale: L) -> PageLocale {
    locale_of::<L>(L::ALL.iter().position(|l| *l == locale).unwrap_or(0))
}

pub(crate) fn locale_of<L: Locale>(index: usize) -> PageLocale {
    let l = L::ALL[index];
    PageLocale {
        index: index as u8,
        tag: l.tag(),
        dir: l.dir().as_str(),
    }
}

fn default_index<L: Locale>() -> usize {
    L::ALL.iter().position(|l| *l == L::DEFAULT).unwrap_or(0)
}

/// The language of a path and the matched route without its prefix (see [`Routed`]). A prefix is matched as it is
/// written in URLs, in lowercase: `/JA/about` is no language's path. `accept` is invoked lazily only when an unprefixed
/// localized route on a site with a prefix on every language needs language negotiation.
fn route_lazy<'a, L: Locale, T, E>(
    path: &'a str,
    found: &dyn Fn(&str) -> Found<T>,
    accept: &mut dyn FnMut() -> Result<Option<String>, E>,
) -> Result<Routed<'a, T>, E> {
    let end = path[1..].find('/').map_or(path.len(), |i| i + 1);
    let first = &path[1..end];
    if let Some(index) = L::ALL
        .iter()
        .position(|l| l.prefix().is_some_and(|p| p.as_str() == first))
    {
        let rest = if end == path.len() { "/" } else { &path[end..] };
        return Ok(match found(rest) {
            Found::Page(langs, matched) | Found::Listed(langs, matched) if langs.has(index) => {
                Routed::Matched(rest, matched, Some(locale_of::<L>(index)))
            }
            _ => Routed::NotFound,
        });
    }
    match found(path) {
        Found::Listed(langs, _) if L::DEFAULT.prefix().is_some() => {
            let accept = accept()?;
            Ok(listed::<L, T>(path, langs, accept.as_deref()))
        }
        #[cfg(feature = "markdown")]
        Found::Folder if L::DEFAULT.prefix().is_some() => {
            let accept = accept()?;
            Ok(listed::<L, T>(path, PageLangs::EVERY, accept.as_deref()))
        }
        #[cfg(feature = "markdown")]
        Found::Folder => Ok(Routed::Unmatched(path)),
        // One page at its path: written in the default language ({hermet:lang})
        Found::Page(PageLangs::UNLOCALIZED, matched) => Ok(Routed::Matched(
            path,
            matched,
            Some(locale_of::<L>(default_index::<L>())),
        )),
        Found::Page(langs, matched) | Found::Listed(langs, matched) => {
            if L::DEFAULT.prefix().is_some() {
                let accept = accept()?;
                Ok(match choose::<L>(accept.as_deref(), langs) {
                    Some(index) => Routed::Redirect(url_in::<L>(index, path)),
                    None => Routed::NotFound,
                })
            } else {
                let index = default_index::<L>();
                if langs.has(index) {
                    Ok(Routed::Matched(path, matched, Some(locale_of::<L>(index))))
                } else {
                    Ok(Routed::NotFound)
                }
            }
        }
        Found::Other(matched) => Ok(Routed::Matched(path, matched, None)),
        Found::Nothing => Ok(Routed::Unmatched(path)),
    }
}

#[cfg(test)]
fn route<'a, L: Locale>(
    path: &'a str,
    found: &dyn Fn(&str) -> Found,
    accept: Option<&str>,
) -> Routed<'a> {
    let mut read = || Ok::<Option<String>, std::convert::Infallible>(accept.map(str::to_string));
    match route_lazy::<L, (), std::convert::Infallible>(path, found, &mut read) {
        Ok(routed) => routed,
        Err(never) => match never {},
    }
}

/// Where a path without a language of a page generated from a list goes: the URL in one of the languages it was
/// written in, chosen by `Accept-Language` among those, or a 404 when it was written in none.
///
/// A list can write a URL in two spellings, without a `/` at its end and with one (as a folder: `/ja/posts/a/`), and
/// each language in either (`/en/posts/a` and `/ja/posts/a/`). The Gate has already sent a path with a `/` at its end
/// to the path without it (`crate::page_path`), so both spellings are looked up, the language is chosen among the
/// languages of both, and the redirect is to the URL that was written in that language: the spelling without a `/`
/// at its end when the list wrote both.
fn listed<'a, L: Locale, T>(
    path: &'a str,
    langs: PageLangs,
    accept: Option<&str>,
) -> Routed<'a, T> {
    listed_by::<L, T>(path, langs, |written| choose::<L>(accept, written))
}

/// [`listed`], with the language chosen by `pick` among the languages the URL was written in (and the page is in)
fn listed_by<'a, L: Locale, T>(
    path: &'a str,
    langs: PageLangs,
    pick: impl Fn(PageLangs) -> Option<usize>,
) -> Routed<'a, T> {
    // `/` itself is the top page, written at `/en` (the empty path) or `/en/`
    let spellings: [String; 2] = match path {
        "/" => [String::new(), "/".to_string()],
        _ => [path.to_string(), format!("{path}/")],
    };
    let mut written = [0_u64; 2];
    for (spelling, mask) in spellings.iter().zip(&mut written) {
        match written_in::<L>(spelling) {
            Err(why) => return Routed::Broken(why),
            Ok(found) => *mask = found.unwrap_or(0),
        }
    }
    let Some(index) = pick(langs.and(PageLangs::only(written[0] | written[1]))) else {
        return Routed::NotFound;
    };
    let spelling = match written[0] >> index & 1 {
        1 => &spellings[0],
        _ => &spellings[1],
    };
    // A language without a prefix (the default one, for a login flow on such a site): the URL itself
    Routed::Redirect(match L::ALL[index].prefix() {
        Some(prefix) => format!("/{}{spelling}", prefix.0),
        None if spelling.is_empty() => "/".to_string(),
        None => spelling.clone(),
    })
}

/// The languages the URL of a list at `path` (without its language) was written in, as bits of `Locale::ALL`, or
/// `None` when it was written in none. An error when the Worker's record is missing, broken, or of another number of
/// languages: the lookup compares the number in the record's header with the site's before it searches, so a record
/// of other languages is an error for a path it has and for one it does not have (a 404 would be an answer). The
/// width of the mask and its bits are checked again here, on what the lookup gives.
fn written_in<L: Locale>(path: &str) -> Result<Option<u64>, String> {
    let languages = L::ALL.len();
    let Some(mask) = record_lookup(path, languages)? else {
        return Ok(None);
    };
    let width = hermet_syntax::langs_record::mask_bytes(languages);
    let mut bits = [0u8; 8];
    if mask.len() != width {
        return Err(format!("the record of languages has masks of {} bytes, and the site has {languages} languages: build the Worker again with hermet build", mask.len()));
    }
    bits[..width].copy_from_slice(&mask);
    let bits = u64::from_le_bytes(bits);
    if bits == 0 || (languages < 64 && bits >> languages != 0) {
        return Err(format!("the record of languages gives {path} languages the site does not have: build the Worker again with hermet build"));
    }
    Ok(Some(bits))
}

/// The mask the Worker's record has for `path`: read by the module static generation puts beside the main module
/// (`hermet-langs.js`), in this isolate. No request is made. The module refuses a record written for another number
/// of languages than `languages`, the site's.
#[cfg(target_arch = "wasm32")]
fn record_lookup(path: &str, languages: usize) -> Result<Option<Vec<u8>>, String> {
    use worker::js_sys::{Function, Reflect, Uint8Array};
    use worker::wasm_bindgen::{JsCast, JsValue};
    let find = Reflect::get(
        &worker::js_sys::global(),
        &JsValue::from_str("__hermetLangsOf"),
    )
    .map_err(|_| "the global object cannot be read".to_string())?;
    let Some(find) = find.dyn_ref::<Function>() else {
        return Err(format!("the Worker has no record of the languages its generated pages were written in ({}): build and deploy it with hermet build", hermet_syntax::langs_record::JS_MODULE));
    };
    let found = find
        .call2(
            &JsValue::NULL,
            &JsValue::from_str(path),
            &JsValue::from(languages as u32),
        )
        .map_err(|e| {
            let why = e
                .dyn_ref::<worker::js_sys::Error>()
                .map(|e| String::from(e.message()))
                .unwrap_or_else(|| "it failed".to_string());
            format!("the record of languages cannot be read: {why}")
        })?;
    if found.is_null() {
        return Ok(None);
    }
    found
        .dyn_into::<Uint8Array>()
        .map(|mask| Some(mask.to_vec()))
        .map_err(|_| "the record of languages gave no mask".to_string())
}

std::thread_local! {
    /// Natively, the record the Gate's tests read in place of the Worker's module (none: the Worker has no record)
    #[cfg(not(target_arch = "wasm32"))]
    static RECORD: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
    /// Number of `record_lookup` invocations on this thread (for regression tests).
    #[cfg(all(test, not(target_arch = "wasm32")))]
    static RECORD_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Natively, the record of the tests ([`RECORD`]), checked as `hermet-langs.js` checks it.
#[cfg(not(target_arch = "wasm32"))]
fn record_lookup(path: &str, languages: usize) -> Result<Option<Vec<u8>>, String> {
    #[cfg(test)]
    RECORD_LOOKUPS.with(|n| n.set(n.get() + 1));
    RECORD.with(|record| {
        let record = record.borrow();
        let Some(bytes) = record.as_deref() else {
            return Err(format!("the Worker has no record of the languages its generated pages were written in ({}): build and deploy it with hermet build", hermet_syntax::langs_record::JS_MODULE));
        };
        let read = hermet_syntax::langs_record::read(bytes)?;
        if read.languages() != languages {
            return Err(format!("the record of languages cannot be read: it was written for {} languages, and the site has {languages}. Build the Worker again with hermet build", read.languages()));
        }
        Ok(read.lookup(path).map(|mask| mask.to_le_bytes()[..hermet_syntax::langs_record::mask_bytes(read.languages())].to_vec()))
    })
}

/// Natively: returns and resets the `record_lookup` invocation count on this thread.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn take_record_lookups() -> usize {
    RECORD_LOOKUPS.with(|n| n.replace(0))
}

/// Natively: the record the Gate reads, in place of the Worker's module, for the tests on this thread.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn set_record(bytes: Option<Vec<u8>>) {
    RECORD.with(|record| *record.borrow_mut() = bytes);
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
    let first_allowed = (0..L::ALL.len()).find(|&i| langs.has(i))?;
    let allowed = |i: &usize| langs.has(*i);
    fn primary(tag: &str) -> &str {
        tag.split('-').next().unwrap_or("")
    }
    let exactly = |range: &str| {
        (0..L::ALL.len())
            .filter(allowed)
            .find(|&i| L::ALL[i].tag().eq_ignore_ascii_case(range))
    };

    let mut best_index: Option<usize> = None;
    let mut best_weight = 0_u16;

    for item in accept.unwrap_or("").split(',') {
        let mut parts = item.split(';');
        let Some(range) = parts.next().map(str::trim) else {
            continue;
        };
        if range.is_empty() || range == "*" {
            continue;
        }
        let Some(weight) = parts
            .find_map(|p| p.trim().strip_prefix("q="))
            .map_or(Some(1000), quality)
        else {
            continue;
        };
        if weight == 0 || weight <= best_weight {
            continue;
        }
        // The range, then the range with its last subtags taken off, one at a time (RFC 4647, lookup): zh-Hant-TW is
        // zh-Hant before it is zh. A subtag of one letter goes with the one after it (x-…, an extension)
        let mut lookup: &str = range;
        let found = loop {
            if let Some(i) = exactly(lookup) {
                break Some(i);
            }
            let Some(at) = lookup.rfind('-') else {
                break None;
            };
            lookup = &lookup[..at];
            if lookup.rfind('-').is_some_and(|at| lookup.len() - at == 2) {
                lookup = &lookup[..lookup.len() - 2];
            }
        };
        // Else a language of the page with the same primary subtag: zh-HK finds zh-Hant or zh-Hans, the first in the
        // order of the enum
        let found = found.or_else(|| {
            let range_primary = primary(range);
            (0..L::ALL.len())
                .filter(allowed)
                .find(|&i| primary(L::ALL[i].tag()).eq_ignore_ascii_case(range_primary))
        });
        if let Some(i) = found {
            if weight == 1000 {
                return Some(i);
            }
            best_index = Some(i);
            best_weight = weight;
        }
    }

    if best_index.is_some() {
        return best_index;
    }
    let default = default_index::<L>();
    if langs.has(default) {
        return Some(default);
    }
    Some(first_allowed)
}

/// A weight of `Accept-Language` (`0.8`), in thousandths; `None` for one that is not a weight.
fn quality(text: &str) -> Option<u16> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let bytes = part.as_bytes();
    if bytes.len() > 3 {
        return None;
    }
    let mut thousandths = 0_u16;
    let mut place = 100_u16;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        thousandths += u16::from(b - b'0') * place;
        place /= 10;
    }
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
        text.push_str(&format!(
            "{}|{}|{};",
            l.tag(),
            l.prefix().map_or("", |p| p.0),
            l.dir().as_str()
        ));
    }
    text.push_str(L::DEFAULT.tag());
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn prefix_of<L: Locale>(segment: &str) -> Option<&'static str> {
    L::ALL
        .iter()
        .find(|l| {
            l.prefix()
                .is_some_and(|p| p.0.eq_ignore_ascii_case(segment))
        })
        .map(|l| l.tag())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::tests::L;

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
    /// a GET API's text
    fn site(path: &str) -> Found {
        match path {
            "/" | "/about" => Found::Page(PageLangs::EVERY, ()),
            "/campaign" => Found::Page(PageLangs::only(1 << 1), ()),
            "/status" => Found::Page(PageLangs::UNLOCALIZED, ()),
            "/feed.xml" => Found::Other(()),
            _ => Found::Nothing,
        }
    }

    fn at<'a, T: Locale>(path: &'a str, accept: Option<&str>) -> Routed<'a> {
        route::<T>(path, &site, accept)
    }

    fn page<T: Locale>(path: &str, index: usize) -> Routed<'_> {
        Routed::Matched(path, (), Some(locale_of::<T>(index)))
    }

    #[test]
    fn the_default_language_without_a_prefix_is_at_the_path_as_written() {
        assert_eq!(at::<L>("/about", None), page::<L>("/about", 0));
        assert_eq!(at::<L>("/ja/about", None), page::<L>("/about", 1));
        assert_eq!(at::<L>("/pt-br/about", None), page::<L>("/about", 2));
        // The top page of a language is /ja; the Gate has already sent /ja/ there
        assert_eq!(at::<L>("/ja", None), page::<L>("/", 1));
        assert_eq!(
            at::<L>("/", Some("ja")),
            page::<L>("/", 0),
            "no redirect when the default language has no prefix"
        );
        // A prefix is matched as URLs are written: /JA/about is no language's path, and no page's
        assert_eq!(at::<L>("/JA/about", None), Routed::Unmatched("/JA/about"));
        assert_eq!(
            at::<L>("/japan/about", None),
            Routed::Unmatched("/japan/about")
        );
        // A page in Japanese only: its English path is a 404, without its load
        assert_eq!(at::<L>("/ja/campaign", None), page::<L>("/campaign", 1));
        assert_eq!(at::<L>("/campaign", Some("ja")), Routed::NotFound);
        assert_eq!(at::<L>("/pt-br/campaign", None), Routed::NotFound);
        // One page at its path, written in the default language
        assert_eq!(at::<L>("/status", None), page::<L>("/status", 0));
        assert_eq!(at::<L>("/ja/status", None), Routed::NotFound);
        // What is not a page is at its path only
        assert_eq!(
            at::<L>("/feed.xml", None),
            Routed::Matched("/feed.xml", (), None)
        );
        assert_eq!(at::<L>("/ja/feed.xml", None), Routed::NotFound);
        assert_eq!(at::<L>("/ja/unknown", None), Routed::NotFound);
        assert_eq!(at::<L>("/unknown", None), Routed::Unmatched("/unknown"));
    }

    #[test]
    fn with_a_prefix_on_every_language_a_path_without_one_redirects() {
        assert_eq!(at::<All>("/en/about", None), page::<All>("/about", 0));
        assert_eq!(at::<All>("/ja/about", None), page::<All>("/about", 1));
        assert_eq!(
            at::<All>("/about", Some("ja-JP,ja;q=0.9,en;q=0.8")),
            Routed::Redirect("/ja/about".into())
        );
        assert_eq!(
            at::<All>("/about", Some("en-US,en;q=0.9")),
            Routed::Redirect("/en/about".into())
        );
        assert_eq!(
            at::<All>("/about", Some("fr")),
            Routed::Redirect("/en/about".into()),
            "a language the site does not have: the default"
        );
        assert_eq!(
            at::<All>("/about", None),
            Routed::Redirect("/en/about".into())
        );
        assert_eq!(at::<All>("/", Some("ja")), Routed::Redirect("/ja".into()));
        // The table of the decision (#302): a page in Japanese only
        assert_eq!(at::<All>("/ja/campaign", None), page::<All>("/campaign", 1));
        assert_eq!(at::<All>("/en/campaign", None), Routed::NotFound);
        assert_eq!(
            at::<All>("/campaign", Some("ja")),
            Routed::Redirect("/ja/campaign".into())
        );
        assert_eq!(
            at::<All>("/campaign", Some("en")),
            Routed::Redirect("/ja/campaign".into())
        );
        assert_eq!(
            at::<All>("/unknown", Some("ja")),
            Routed::Unmatched("/unknown"),
            "no page: no redirect (the Gate answers 404)"
        );
        // An unlocalized page and what is not a page stay at their paths
        assert_eq!(at::<All>("/status", Some("ja")), page::<All>("/status", 0));
        assert_eq!(at::<All>("/en/status", None), Routed::NotFound);
        assert_eq!(
            at::<All>("/feed.xml", Some("ja")),
            Routed::Matched("/feed.xml", (), None)
        );
    }

    #[test]
    fn accept_language_is_read_lazily_only_for_unprefixed_redirects() {
        let mut reads = 0usize;
        let mut check = |path: &'static str, expected_reads: usize| {
            reads = 0;
            let mut reader = || {
                reads += 1;
                Ok::<Option<String>, ()>(Some("ja".to_string()))
            };
            let _ = route_lazy::<All, (), ()>(path, &site, &mut reader).unwrap();
            assert_eq!(reads, expected_reads, "All {path}");
        };
        check("/en/about", 0);
        check("/ja/about", 0);
        check("/en/campaign", 0);
        check("/status", 0);
        check("/feed.xml", 0);
        check("/unknown", 0);
        check("/about", 1);
        check("/campaign", 1);
        // Default without prefix never needs Accept-Language
        reads = 0;
        let mut reader = || {
            reads += 1;
            Ok::<Option<String>, ()>(Some("ja".to_string()))
        };
        let _ = route_lazy::<L, (), ()>("/about", &site, &mut reader).unwrap();
        let _ = route_lazy::<L, (), ()>("/ja/about", &site, &mut reader).unwrap();
        assert_eq!(reads, 0);
    }

    /// A site's pages generated from a list (`/posts/{slug}`, `/{page}` for `/`): the Gate finds the page, and the
    /// record says which languages each URL was written in
    fn listed_site(path: &str) -> Found {
        match path {
            "/" => Found::Listed(PageLangs::EVERY, ()),
            _ if path
                .strip_prefix("/posts/")
                .is_some_and(|slug| !slug.is_empty() && !slug.contains('/')) =>
            {
                Found::Listed(PageLangs::EVERY, ())
            }
            "/only-ja" => Found::Listed(PageLangs::only(1 << 1), ()),
            _ => Found::Nothing,
        }
    }

    fn listed_at<'a, T: Locale>(path: &'a str, accept: Option<&str>) -> Routed<'a> {
        route::<T>(path, &listed_site, accept)
    }

    fn record(languages: usize, entries: &[(&str, u64)]) -> Vec<u8> {
        hermet_syntax::langs_record::write(
            languages,
            &entries.iter().map(|(p, m)| (p.to_string(), *m)).collect(),
        )
        .unwrap()
    }

    #[test]
    fn a_page_of_a_list_is_redirected_among_the_languages_its_url_was_written_in() {
        set_record(Some(record(
            2,
            &[
                ("/posts/a", 0b11),
                ("/posts/b", 0b01),
                ("/posts/c/", 0b10),
                ("", 0b11),
                ("/only-ja", 0b11),
            ],
        )));
        // Written in both: the visitor's language
        assert_eq!(
            listed_at::<All>("/posts/a", Some("ja")),
            Routed::Redirect("/ja/posts/a".into())
        );
        assert_eq!(
            listed_at::<All>("/posts/a", None),
            Routed::Redirect("/en/posts/a".into())
        );
        // Written in English only: English, whatever the visitor asks for
        assert_eq!(
            listed_at::<All>("/posts/b", Some("ja")),
            Routed::Redirect("/en/posts/b".into())
        );
        // Written in no language: a 404, with no redirect
        assert_eq!(listed_at::<All>("/posts/x", Some("ja")), Routed::NotFound);
        assert_eq!(listed_at::<All>("/posts/x", None), Routed::NotFound);
        // Written as a folder: to the URL that was written
        assert_eq!(
            listed_at::<All>("/posts/c", Some("en")),
            Routed::Redirect("/ja/posts/c/".into())
        );
        // The top page, written at /en and /ja
        assert_eq!(
            listed_at::<All>("/", Some("ja")),
            Routed::Redirect("/ja".into())
        );
        // The record does not add a language the page is not in
        assert_eq!(
            listed_at::<All>("/only-ja", Some("en")),
            Routed::Redirect("/ja/only-ja".into())
        );
        // The path of a language is routed as before: the Gate answers 404 for a URL that was not generated
        assert_eq!(
            listed_at::<All>("/ja/posts/b", None),
            page::<All>("/posts/b", 1)
        );
        assert_eq!(listed_at::<All>("/ja/nothing/here", None), Routed::NotFound);
        // The top page written as a folder, at /en/ only
        set_record(Some(record(2, &[("/", 0b01)])));
        assert_eq!(
            listed_at::<All>("/", Some("ja")),
            Routed::Redirect("/en/".into())
        );
        set_record(None);
    }

    #[test]
    fn a_url_written_in_one_spelling_in_one_language_and_in_the_other_in_another_is_found_in_both()
    {
        // /en/posts/a and /ja/posts/a/: the language is chosen among both, and the redirect is to the URL written in it
        set_record(Some(record(
            2,
            &[
                ("/posts/a", 0b01),
                ("/posts/a/", 0b10),
                ("", 0b10),
                ("/", 0b01),
                ("/posts/both", 0b11),
                ("/posts/both/", 0b10),
            ],
        )));
        assert_eq!(
            listed_at::<All>("/posts/a", Some("ja")),
            Routed::Redirect("/ja/posts/a/".into())
        );
        assert_eq!(
            listed_at::<All>("/posts/a", Some("en")),
            Routed::Redirect("/en/posts/a".into())
        );
        assert_eq!(
            listed_at::<All>("/posts/a", Some("fr")),
            Routed::Redirect("/en/posts/a".into())
        );
        // The top page: /ja and /en/
        assert_eq!(
            listed_at::<All>("/", Some("ja")),
            Routed::Redirect("/ja".into())
        );
        assert_eq!(
            listed_at::<All>("/", Some("en")),
            Routed::Redirect("/en/".into())
        );
        // Written in both spellings in one language: the one without a / at its end
        assert_eq!(
            listed_at::<All>("/posts/both", Some("ja")),
            Routed::Redirect("/ja/posts/both".into())
        );
        set_record(None);
    }

    #[test]
    fn a_missing_or_broken_record_is_an_error_and_not_a_page_with_no_translation() {
        set_record(None);
        assert!(
            matches!(listed_at::<All>("/posts/a", Some("ja")), Routed::Broken(why) if why.contains("has no record"))
        );
        let mut broken = record(2, &[("/posts/a", 0b11)]);
        broken[4] = 9;
        set_record(Some(broken));
        assert!(
            matches!(listed_at::<All>("/posts/a", None), Routed::Broken(why) if why.contains("is broken") && why.contains("version is 9"))
        );
        // A record of other languages than the site's (2): an error for a path it has and for one it does not have,
        // whatever the width of its masks and whatever bits they have
        for (languages, mask) in [(3, 0b001), (3, 0b100), (9, 0b1), (1, 0b1)] {
            set_record(Some(record(languages, &[("/posts/a", mask)])));
            for path in ["/posts/a", "/posts/zzz"] {
                let said = format!("it was written for {languages} languages, and the site has 2");
                assert!(
                    matches!(listed_at::<All>(path, None), Routed::Broken(why) if why.contains(&said)),
                    "{languages} {mask:#b} {path}"
                );
            }
        }
        // What does not read the record is not stopped by it: the path of a language, and a page that is not listed
        set_record(None);
        assert_eq!(
            listed_at::<All>("/ja/posts/a", None),
            page::<All>("/posts/a", 1)
        );
        assert_eq!(
            at::<All>("/about", Some("ja")),
            Routed::Redirect("/ja/about".into())
        );
    }

    /// A login's language is one the visitor chose: that language exactly, else the default language, else the first
    /// the URL was written in. Not another region of it, as `Accept-Language` chooses for a visit (#416)
    #[test]
    fn the_url_of_a_list_in_a_language_is_that_language_exactly() {
        let url = HooksOf::<Pt>::LOGIN.listed_url;
        // en, pt-PT: from pt-BR, the default language (not the first in the enum), not the other region
        set_record(Some(record(
            3,
            &[
                ("/posts/a", 0b101),
                ("/posts/b", 0b001),
                ("/posts/c", 0b011),
            ],
        )));
        assert_eq!(
            url("/posts/a", PageLangs::EVERY, 1),
            Some("/en/posts/a".to_string())
        );
        // pt-PT only: the first it was written in. Both regions: the one chosen
        assert_eq!(
            url("/posts/b", PageLangs::EVERY, 1),
            Some("/pt-pt/posts/b".to_string())
        );
        assert_eq!(
            url("/posts/c", PageLangs::EVERY, 1),
            Some("/pt-br/posts/c".to_string())
        );
        assert_eq!(
            url("/posts/c", PageLangs::EVERY, 0),
            Some("/pt-pt/posts/c".to_string())
        );
        // Written in none, and no record: None
        assert_eq!(url("/posts/z", PageLangs::EVERY, 1), None);
        set_record(None);
        assert_eq!(url("/posts/a", PageLangs::EVERY, 1), None);
    }

    /// Two regions of one language, each with a prefix, and the default language last: `enum Pt {
    /// #[locale(tag = "pt-PT")] PtPt, #[locale(tag = "pt-BR")] PtBr, #[locale(default)] En }`
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Pt {
        PtPt,
        PtBr,
        En,
    }
    impl Locale for Pt {
        const ALL: &'static [Self] = &[Pt::PtPt, Pt::PtBr, Pt::En];
        const DEFAULT: Self = Pt::En;
        fn tag(self) -> &'static str {
            match self {
                Pt::En => "en",
                Pt::PtPt => "pt-PT",
                Pt::PtBr => "pt-BR",
            }
        }
        fn prefix(self) -> Option<Prefix> {
            const EN: Prefix = Prefix::new("en");
            const PT: Prefix = Prefix::new("pt-pt");
            const BR: Prefix = Prefix::new("pt-br");
            Some(match self {
                Pt::En => EN,
                Pt::PtPt => PT,
                Pt::PtBr => BR,
            })
        }
        fn dir(self) -> Dir {
            Dir::Ltr
        }
    }

    #[test]
    fn without_a_prefix_on_the_default_language_no_record_is_read() {
        set_record(None);
        // The default language's URL is the path itself: Static Assets answers it, or the Gate answers 404
        assert_eq!(
            listed_at::<L>("/posts/b", Some("ja")),
            page::<L>("/posts/b", 0)
        );
        assert_eq!(
            listed_at::<L>("/ja/posts/b", None),
            page::<L>("/posts/b", 1)
        );
    }

    /// A login flow's `then` in a list, on such a site: the URL in the default language is the path itself
    #[test]
    fn without_a_prefix_on_the_default_language_the_url_of_a_list_in_it_is_the_path() {
        let url = HooksOf::<L>::LOGIN.listed_url;
        set_record(Some(record(
            3,
            &[("/posts/a", 0b011), ("/posts/b/", 0b001), ("/", 0b001)],
        )));
        assert_eq!(
            url("/posts/a", PageLangs::EVERY, 0),
            Some("/posts/a".to_string())
        );
        assert_eq!(
            url("/posts/a", PageLangs::EVERY, 1),
            Some("/ja/posts/a".to_string())
        );
        assert_eq!(
            url("/posts/b", PageLangs::EVERY, 1),
            Some("/posts/b/".to_string())
        );
        assert_eq!(url("/", PageLangs::EVERY, 1), Some("/".to_string()));
        set_record(None);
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
        assert_eq!(
            choose::<Zh>(Some("zh-Hant-TW"), every),
            Some(2),
            "zh-Hant before zh"
        );
        assert_eq!(
            choose::<Zh>(Some("sr-Latn-RS"), every),
            Some(4),
            "sr-Latn before sr"
        );
        assert_eq!(
            choose::<Zh>(Some("zh-Hant-x-private"), every),
            Some(2),
            "a private use subtag goes with its x"
        );
        assert_eq!(
            choose::<Zh>(Some("zh-HK"), every),
            Some(1),
            "the same primary subtag, else: the first in the enum"
        );
        assert_eq!(
            choose::<Zh>(Some("zh-Hant-TW"), PageLangs::only(0b00011)),
            Some(1),
            "a page in zh-Hans only"
        );
        assert_eq!(choose::<Zh>(Some("zh-Hant-TW, sr-Latn"), every), Some(2));
    }

    #[test]
    fn accept_language_is_read_by_weight() {
        let every = PageLangs::EVERY;
        assert_eq!(choose::<L>(Some("pt-BR"), every), Some(2));
        assert_eq!(
            choose::<L>(Some("pt"), every),
            Some(2),
            "a primary subtag matches a tag with a region"
        );
        assert_eq!(
            choose::<L>(Some("ja-JP"), every),
            Some(1),
            "a region matches the language"
        );
        assert_eq!(choose::<L>(Some("en;q=0.5, ja"), every), Some(1));
        assert_eq!(
            choose::<L>(Some("ja;q=0.5, en;q=0.5"), every),
            Some(1),
            "equal weights: the order of the header"
        );
        assert_eq!(
            choose::<L>(Some("ja;q=0, fr"), every),
            Some(0),
            "q=0 is not wanted"
        );
        assert_eq!(choose::<L>(Some("ja;q=2"), every), Some(0), "not a weight");
        assert_eq!(choose::<L>(Some("*"), every), Some(0));
        assert_eq!(
            choose::<L>(Some("en"), PageLangs::only(1 << 2)),
            Some(2),
            "the page's own language when the default is not one"
        );
        assert_eq!(choose::<L>(Some("ja"), PageLangs::UNLOCALIZED), None);
        assert_eq!(quality("0.875"), Some(875));
        assert_eq!(quality("1.000"), Some(1000));
        assert_eq!(quality("0.1234"), None);
        assert_eq!(quality("1.5"), None);
    }

    #[test]
    fn quality_parses_weights_without_allocating() {
        for (input, expected) in [
            ("0", Some(0)),
            ("0.", Some(0)),
            ("0.0", Some(0)),
            ("0.00", Some(0)),
            ("0.000", Some(0)),
            ("0.8", Some(800)),
            ("0.87", Some(870)),
            ("0.875", Some(875)),
            ("0.05", Some(50)),
            ("0.005", Some(5)),
            ("1", Some(1000)),
            ("1.", Some(1000)),
            ("1.0", Some(1000)),
            ("1.00", Some(1000)),
            ("1.000", Some(1000)),
            ("0.1234", None),
            ("1.0000", None),
            ("1.001", None),
            ("1.5", None),
            ("2", None),
            ("", None),
            ("-0.5", None),
            ("+0.5", None),
            ("00", None),
            ("0.a", None),
            ("0.1.2", None),
            (" 0.5", None),
            ("0.5 ", None),
        ] {
            assert_eq!(quality(input), expected, "quality({input:?})");
        }
    }

    #[test]
    fn accept_language_preserves_order_and_exits_early_at_weight_1000() {
        let every = PageLangs::EVERY;
        // Equal weights preserve header order, including across non-matching entries
        assert_eq!(
            choose::<L>(Some("fr;q=0.7, pt-BR;q=0.7, ja;q=0.7, en;q=0.7"), every),
            Some(2)
        );
        // Higher weight later in the header wins over lower earlier match
        assert_eq!(
            choose::<L>(Some("en;q=0.5, ja;q=0.8, pt-BR;q=0.8"), every),
            Some(1)
        );
        // Weight 1000 exits immediately on the first matching entry
        assert_eq!(choose::<L>(Some("fr, ja, en"), every), Some(1));
        assert_eq!(
            choose::<L>(Some("en;q=0.5, ja;q=1.0, pt-BR"), every),
            Some(1)
        );
        // Case-insensitive primary subtag fallback
        assert_eq!(choose::<Zh>(Some("ZH-hk"), every), Some(1));
        assert_eq!(choose::<L>(Some("PT"), every), Some(2));
        // Missing or empty header falls back to default, or first allowed if default is excluded
        assert_eq!(choose::<L>(None, every), Some(0));
        assert_eq!(choose::<L>(Some(" , , "), every), Some(0));
        assert_eq!(choose::<L>(None, PageLangs::only(1 << 1 | 1 << 2)), Some(1));
        // No allowed languages returns None immediately
        assert_eq!(choose::<L>(Some("en, ja"), PageLangs::only(0)), None);
        assert_eq!(choose::<L>(Some("en, ja"), PageLangs::only(1 << 10)), None);
    }

    #[test]
    fn accept_language_preserves_selection_across_long_headers_ranges_and_params() {
        let every = PageLangs::EVERY;

        // Entry count around and beyond 32 entries: later matches are still selected
        let at_32 = format!("{}ja", "fr,".repeat(31));
        assert_eq!(choose::<L>(Some(&at_32), every), Some(1));
        let past_32 = format!("{}ja", "fr,".repeat(32));
        assert_eq!(choose::<L>(Some(&past_32), every), Some(1));
        let past_32_weighted = format!("en;q=0.5, {}ja;q=0.8", "fr;q=0.9, ".repeat(32));
        assert_eq!(choose::<L>(Some(&past_32_weighted), every), Some(1));
        let past_32_lower = format!("en;q=0.8, {}ja;q=0.5", "fr;q=0.9, ".repeat(32));
        assert_eq!(choose::<L>(Some(&past_32_lower), every), Some(0));

        // Range length around and beyond 64 bytes: RFC 4647 fallback still matches
        let within_64 = format!("zh-Hant{}", "-aa".repeat(15));
        assert!(within_64.len() <= 64);
        assert_eq!(choose::<Zh>(Some(&within_64), every), Some(2));
        let over_64_ja = format!("ja{}", "-a".repeat(32));
        assert!(over_64_ja.len() > 64);
        assert_eq!(choose::<L>(Some(&over_64_ja), every), Some(1));
        let over_64_zh = format!("zh-Hant{}", "-aa".repeat(25));
        assert!(over_64_zh.len() > 64);
        assert_eq!(choose::<Zh>(Some(&over_64_zh), every), Some(2));

        // Parameter count around and beyond 8 parameters: q= is still respected
        assert_eq!(
            choose::<L>(Some("ja;x;x;x;x;x;x;x;q=0,en;q=0.7"), every),
            Some(0)
        );
        assert_eq!(
            choose::<L>(Some("ja;x;x;x;x;x;x;x;x;q=0,en;q=0.7"), every),
            Some(0)
        );
        assert_eq!(
            choose::<L>(Some("ja;x;x;x;x;x;x;x;x;q=0.5,en;q=0.7"), every),
            Some(0)
        );
        assert_eq!(
            choose::<L>(Some("ja;x;x;x;x;x;x;x;x;q=2,en;q=0.7"), every),
            Some(0)
        );
        assert_eq!(
            choose::<L>(Some("en;q=0.5,ja;x;x;x;x;x;x;x;x;q=0.8"), every),
            Some(1)
        );
    }

    #[test]
    fn the_fingerprint_is_what_the_declaration_decides() {
        assert_eq!(fingerprint::<L>(), fingerprint::<L>());
        assert_ne!(fingerprint::<L>(), fingerprint::<All>());
        assert_eq!(fingerprint::<L>().len(), 16);
        // Each thing the declaration decides, changed alone, changes the fingerprint, and so the key of every page kept
        // across deploys (Issue #302, part 5): a deploy that changes it does not serve what the deploy before kept
        macro_rules! declared {
            ($name:ident, default $default:literal, [$($i:literal => ($tag:literal, $prefix:expr, $dir:ident)),*]) => {
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                struct $name(usize);
                impl Locale for $name {
                    const ALL: &'static [Self] = &[$($name($i)),*];
                    const DEFAULT: Self = $name($default);
                    fn tag(self) -> &'static str {
                        match self.0 { $($i => $tag,)* _ => unreachable!() }
                    }
                    fn prefix(self) -> Option<Prefix> {
                        match self.0 { $($i => { let prefix: Option<&'static str> = $prefix; prefix.map(Prefix::new) })* _ => unreachable!() }
                    }
                    fn dir(self) -> Dir {
                        match self.0 { $($i => Dir::$dir,)* _ => unreachable!() }
                    }
                }
            };
        }
        declared!(Before, default 0, [0 => ("en", Some("en"), Ltr), 1 => ("ja", Some("ja"), Ltr)]);
        declared!(Same, default 0, [0 => ("en", Some("en"), Ltr), 1 => ("ja", Some("ja"), Ltr)]);
        declared!(OtherDefault, default 1, [0 => ("en", Some("en"), Ltr), 1 => ("ja", Some("ja"), Ltr)]);
        declared!(OneMore, default 0, [0 => ("en", Some("en"), Ltr), 1 => ("ja", Some("ja"), Ltr), 2 => ("fr", Some("fr"), Ltr)]);
        declared!(OneLess, default 0, [0 => ("en", Some("en"), Ltr)]);
        declared!(OtherOrder, default 1, [0 => ("ja", Some("ja"), Ltr), 1 => ("en", Some("en"), Ltr)]);
        declared!(NoPrefixOnTheDefault, default 0, [0 => ("en", None, Ltr), 1 => ("ja", Some("ja"), Ltr)]);
        declared!(OtherTag, default 0, [0 => ("en", Some("en"), Ltr), 1 => ("ja-JP", Some("ja"), Ltr)]);
        declared!(OtherDirection, default 0, [0 => ("en", Some("en"), Ltr), 1 => ("ja", Some("ja"), Rtl)]);
        assert_eq!(
            fingerprint::<Before>(),
            fingerprint::<Same>(),
            "the same declaration in another type keeps the pages"
        );
        for (changed, after) in [
            ("the default language", fingerprint::<OtherDefault>()),
            ("a language added", fingerprint::<OneMore>()),
            ("a language taken out", fingerprint::<OneLess>()),
            ("the order of the languages", fingerprint::<OtherOrder>()),
            (
                "the form of the prefix",
                fingerprint::<NoPrefixOnTheDefault>(),
            ),
            ("a tag", fingerprint::<OtherTag>()),
            ("a direction", fingerprint::<OtherDirection>()),
        ] {
            assert_ne!(fingerprint::<Before>(), after, "{changed}");
        }
        assert_eq!(prefix_of::<L>("PT-BR"), Some("pt-BR"));
        assert_eq!(prefix_of::<L>("en"), None);
    }

    /// The language the templates would be written in now
    fn now() -> Option<&'static str> {
        rendering().map(|locale| locale.tag)
    }

    /// Waits once: pending on the first poll, ready on the second
    struct Once(bool);
    impl std::future::Future for Once {
        type Output = ();
        fn poll(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<()> {
            if std::mem::replace(&mut self.0, true) {
                std::task::Poll::Ready(())
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }
    }

    fn poll<T>(
        work: &mut std::pin::Pin<Box<dyn std::future::Future<Output = T> + '_>>,
    ) -> std::task::Poll<T> {
        work.as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    }

    /// The field `{hermet:lang-field}` writes now
    fn field() -> String {
        let mut out = String::new();
        __lang_field(&mut out);
        out
    }

    #[test]
    fn two_works_polled_in_turn_each_write_in_their_own_language() {
        let work = || async {
            let before = (now(), field());
            Once(false).await;
            (before, (now(), field()))
        };
        let mut ja = in_language(Some(locale_of::<L>(1)), Box::pin(work()));
        let mut pt = in_language(Some(locale_of::<L>(2)), Box::pin(work()));
        assert!(poll(&mut ja).is_pending());
        assert!(
            rendering_is_empty(),
            "nothing is left set between two polls"
        );
        assert!(poll(&mut pt).is_pending());
        assert!(rendering_is_empty());
        let std::task::Poll::Ready(pt) = poll(&mut pt) else {
            panic!("pt is ready")
        };
        let std::task::Poll::Ready(ja) = poll(&mut ja) else {
            panic!("ja is ready")
        };
        let ja_field = r#"<input type="hidden" name="hermet-lang" value="ja">"#.to_string();
        let pt_field = r#"<input type="hidden" name="hermet-lang" value="pt-BR">"#.to_string();
        assert_eq!(
            ja,
            ((Some("ja"), ja_field.clone()), (Some("ja"), ja_field)),
            "the language is kept across an await"
        );
        assert_eq!(
            pt,
            ((Some("pt-BR"), pt_field.clone()), (Some("pt-BR"), pt_field))
        );
        assert!(rendering_is_empty());
    }

    #[test]
    fn a_work_in_another_language_inside_one_puts_the_outer_language_back() {
        let mut outer = in_language(
            Some(locale_of::<L>(1)),
            Box::pin(async {
                let inner = in_language(
                    Some(locale_of::<L>(2)),
                    Box::pin(async {
                        Once(false).await;
                        now()
                    }),
                )
                .await;
                (inner, now())
            }),
        );
        assert!(poll(&mut outer).is_pending());
        assert_eq!(
            poll(&mut outer),
            std::task::Poll::Ready((Some("pt-BR"), Some("ja")))
        );
        // None leaves the language as it is: a page's work with none, inside another's
        let mut none = in_language(
            Some(locale_of::<L>(1)),
            Box::pin(async { in_language(None, Box::pin(async { now() })).await }),
        );
        assert_eq!(poll(&mut none), std::task::Poll::Ready(Some("ja")));
        assert!(rendering_is_empty());
    }

    #[test]
    fn nothing_is_left_set_when_a_work_is_dropped_or_panics() {
        let mut dropped = in_language(Some(locale_of::<L>(1)), Box::pin(Once(false)));
        assert!(poll(&mut dropped).is_pending());
        drop(dropped);
        assert!(
            rendering_is_empty(),
            "a work dropped before it finishes (a timeout) leaves nothing"
        );
        let panicked = std::panic::catch_unwind(|| {
            let mut work = in_language(
                Some(locale_of::<L>(1)),
                Box::pin(async { panic!("a load that panics") }),
            );
            let _ = poll::<()>(&mut work);
        });
        assert!(panicked.is_err());
        assert!(rendering_is_empty(), "put back when the work panics");
    }

    #[test]
    fn the_language_field_is_written_only_in_a_known_language() {
        // No language: written as nothing, and recorded; it does not send the default one, nor stop the Worker
        assert_eq!(watched(field), (String::new(), true));
        // The site's default language, which {hermet:lang} falls back to, is not taken by the field
        let default = locale_of::<L>(0);
        in_site(default, || {
            assert_eq!(__page_lang(), "en");
            assert_eq!(watched(field), (String::new(), true));
        });
        assert_eq!(
            watched(|| render_in(Some(locale_of::<L>(1)), field)),
            (
                r#"<input type="hidden" name="hermet-lang" value="ja">"#.to_string(),
                false
            )
        );
        // Static generation calls the load and polls it inside with_page: the language is set there
        with_page(locale_of::<L>(2), "/pt-br/about", &mut || {
            assert_eq!(now(), Some("pt-BR"))
        });
        assert!(rendering_is_empty());
    }

    #[test]
    fn the_language_being_rendered_is_put_back() {
        let ja = locale_of::<L>(1);
        let pt = locale_of::<L>(2);
        assert!(rendering_is_empty());
        render_in(Some(ja), || {
            assert_eq!(__page_lang(), "ja");
            render_in(Some(pt), || assert_eq!(__page_lang(), "pt-BR"));
            assert_eq!(
                __page_lang(),
                "ja",
                "a rendering inside another puts the outer language back"
            );
            render_in(None, || {
                assert_eq!(__page_lang(), "ja", "None leaves the language as it is")
            });
        });
        assert!(rendering_is_empty());
        let panicked =
            std::panic::catch_unwind(|| render_in(Some(ja), || panic!("a template that panics")));
        assert!(panicked.is_err());
        assert!(rendering_is_empty(), "put back when the rendering panics");

        with_page(ja, "/ja/about", &mut || {
            assert_eq!(page_locale(), Some(ja));
            with_page(pt, "/pt-br/about", &mut || {
                assert_eq!(page_locale(), Some(pt))
            });
            assert_eq!(page_locale(), Some(ja));
        });
        assert_eq!(page_locale(), None);
    }

    /// What is recorded now, outside any work's own record
    fn recorded() -> bool {
        FIELD_REFUSED.with(|refused| refused.get())
    }

    /// A work that writes the field without a language before an await (`before`) and after it (`after`)
    fn writing(
        before: bool,
        after: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
        Box::pin(async move {
            if before {
                field();
            }
            Once(false).await;
            if after {
                field();
            }
        })
    }

    fn poll_watched<T>(work: &mut Watched<'_, T>) -> std::task::Poll<(T, bool)> {
        std::future::Future::poll(
            std::pin::Pin::new(work),
            &mut std::task::Context::from_waker(std::task::Waker::noop()),
        )
    }

    #[test]
    fn a_works_record_of_the_field_is_kept_across_its_awaits_and_apart_from_other_works() {
        // Written when the work is made, before an await, after it, or not at all; polled in turn
        let mut at_call = watch(|| {
            field();
            writing(false, false)
        });
        assert!(!recorded(), "taken with the work once it is made");
        let mut before = watch(|| writing(true, false));
        let mut after = watch(|| writing(false, true));
        let mut none = watch(|| writing(false, false));
        for work in [&mut at_call, &mut before, &mut after, &mut none] {
            assert!(poll_watched(work).is_pending());
            assert!(!recorded(), "nothing is left for the next work");
        }
        // Found after the await, in the work that wrote it, and in no other
        assert_eq!(poll_watched(&mut none), std::task::Poll::Ready(((), false)));
        assert_eq!(poll_watched(&mut after), std::task::Poll::Ready(((), true)));
        assert_eq!(
            poll_watched(&mut before),
            std::task::Poll::Ready(((), true)),
            "written before the await, found after it"
        );
        assert_eq!(
            poll_watched(&mut at_call),
            std::task::Poll::Ready(((), true)),
            "written when it was made, found at its end"
        );
        assert!(!recorded());
    }

    #[test]
    fn a_work_inside_another_keeps_its_own_record() {
        // The outer work wrote before the inner one ran, and the inner one writes: each keeps its own
        let mut outer = watch(|| {
            Box::pin(async {
                field();
                let inner = watch(|| writing(false, true)).await;
                (inner.1, recorded())
            })
        });
        assert!(poll_watched(&mut outer).is_pending());
        assert_eq!(
            poll_watched(&mut outer),
            std::task::Poll::Ready(((true, true), true)),
            "the outer one's record is still there after the inner one"
        );
        // An outer work that writes nothing is not marked by an inner one that does
        let mut clean = watch(|| Box::pin(async { watch(|| writing(true, false)).await.1 }));
        assert!(poll_watched(&mut clean).is_pending());
        assert_eq!(
            poll_watched(&mut clean),
            std::task::Poll::Ready((true, false))
        );
        // The same without futures
        assert_eq!(watched(|| watched(field).1), (true, false));
        assert!(!recorded());
    }

    #[test]
    fn a_record_is_not_left_behind_when_a_work_is_dropped_or_panics() {
        // Dropped after it wrote, before its end (a timeout, a request that went away)
        let mut dropped = watch(|| writing(true, false));
        assert!(poll_watched(&mut dropped).is_pending());
        drop(dropped);
        assert!(!recorded());
        assert_eq!(
            watched(|| ()),
            ((), false),
            "the next work starts with nothing"
        );
        // A poll that panics after it wrote
        let mut panics = watch(|| {
            Box::pin(async {
                field();
                panic!("the work panics");
            })
        });
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| poll_watched(&mut panics)))
                .is_err()
        );
        assert!(!recorded());
        assert!(std::panic::catch_unwind(|| watched(|| {
            field();
            panic!("the call panics");
        }))
        .is_err());
        assert!(!recorded());
        // Written outside any work (a queue's consumer, a cron): logged only. A work run after it does not take it, and
        // what was there is put back after the work's poll
        field();
        assert!(recorded());
        let mut later = watch(|| writing(false, false));
        assert!(poll_watched(&mut later).is_pending());
        assert!(recorded(), "put back as it was");
        assert_eq!(
            poll_watched(&mut later),
            std::task::Poll::Ready(((), false))
        );
        FIELD_REFUSED.with(|refused| refused.set(false));
    }
}
