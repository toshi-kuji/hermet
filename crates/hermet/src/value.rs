//! Values that can be inserted into templates, and escaping (plan 10.3).

/// A renderable template. Site template types implement it with `hermet::template!` (plan 10.3). Inside Hermet,
/// a rendered `Markup` implements it too (so content chosen by a branch can be returned without a wrapper template).
///
/// The implementation's method is named `__hermet_render`, so the name says "do not write this by hand", and it is hidden from the docs.
/// In Rust, whatever a macro writes into the site's crate, the site's code could also write. So types alone do not close this off:
/// if the site's `src/` has a hand-written `impl Template` or `__hermet_render`, hermet-build stops the build.
///
/// Every template also says which Server Island placeholders it has ([`Islands`], written by the same macro), so a
/// generic layout function needs no extra bound (prototype, 2026-11-26).
pub trait Template: Islands {
    #[doc(hidden)]
    fn __hermet_render(&self, out: &mut String);

    #[doc(hidden)]
    fn __hermet_size_hint(&self) -> usize {
        0
    }

    fn to_html(&self) -> String {
        let mut out = String::with_capacity(self.__hermet_size_hint());
        self.__hermet_render(&mut out);
        out
    }
}

/// A view that is a whole HTML document: the kind a page may return as it is (2026-11-25).
///
/// `hermet::template!` implements it for a template that has `<head>…</head>` and then `<body>` (outside comments,
/// `<template>`, `<style>`, `<script>` and attribute values). A fragment, such as a page body meant for the site's layout,
/// does not get it, so registering that page without the layout is a compile error and not a page with no `<head>` at run
/// time. `Markup` does not implement it either: a `load` cannot return rendered pieces in its place.
///
/// Like `Template`, it is written only by the macro: hermet-build stops a hand-written `impl DocumentTemplate` in the site's `src/`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a whole HTML document, so a page cannot return it as it is",
    label = "this page's view is a fragment: its template has no `<head>…</head>` followed by `<body>`",
    note = "put the page in the site's layout (for example `framed(PageBody::new(load))`), or make its template a whole document",
    note = "a page given to `Page::at` as a `load` or as `hermet::html!(…)` goes in the layout with `.layout(f)`, written after `Page::at(…)` and before the cache is chosen",
    note = "a page passed to `Page::at` as it is (a `PageBody`, or a `load`) needs a view that `hermet::template!` made from a whole document; a `load` cannot return `Markup`",
    note = "`PageBody::map(f)` closes the page, so `f` returns a whole document: the site's layout"
)]
pub trait DocumentTemplate {
    /// Whether this is the standard page of a folder of Markdown (`hermet::markdown::page`): its pages get Hermet's
    /// standard CSS. `false` for every template of a site. A function with `Self: Sized`, and not a constant: the
    /// trait can then still be named as `dyn DocumentTemplate`, as before the standard page
    #[doc(hidden)]
    fn __markdown_standard() -> bool
    where
        Self: Sized,
    {
        false
    }
}

/// `dyn DocumentTemplate` is a type, as it was in 0.12.0: nothing added to the trait may take that away.
const _: fn(&dyn DocumentTemplate) = |_| ();

/// The Server Islands a template wires to its own placeholders (`data-island`), from `hermet::template!(View, "…", islands {
/// "cart": cart::render, … })` (2026-11-26).
///
/// The macro checks the block against the template at compile time: every placeholder outside `<template>` has exactly one
/// entry and every entry has a placeholder, and no placeholder appears twice. `PLACEHOLDER_NAMES` lists the placeholders, so a page and
/// its layout can be checked for the same name. A template with placeholders and no block does not compile (2026-11-27:
/// the block is the only way to register a Server Island).
#[doc(hidden)]
pub trait Islands {
    /// The placeholders (`data-island`) in this template, outside `<template>`, in order.
    const PLACEHOLDER_NAMES: &'static [&'static str] = &[];
    /// What the template writes of its page's language on `<html>`: 1 for a `lang` or `dir` written as text, 2 for
    /// `{hermet:lang}` or `{hermet:dir}` (`hermet_syntax::page_language`); and 4 for `{hermet:lang-field}` anywhere
    /// (`hermet_syntax::PAGE_LANG_FIELD`).
    const PAGE_LANGUAGE: u8 = 0;
    /// Registers the Islands of the `islands { … }` block.
    fn wire<K: crate::IslandWiring>(_islands: &mut crate::IslandRegistry<K>) {}
}
// Rendered Markup is not a template the macro made: it wires nothing (a page that returns it is refused at `Page::at`)
impl Islands for Markup {}

/// A template without Server Island placeholders (`data-island`): the only kind `Markup::of` and `Markup::each` embed,
/// and the only kind a Server Island's render function returns (2026-11-26, the render functions 2026-11-27).
/// `hermet::template!` implements it for a fragment whose HTML has no placeholder (outside `<template>`): not for a whole
/// document, which is a page and is never embedded. A hand-written impl stops the build.
///
/// An Island returning a template with placeholders would send only the placeholders: the Islands of that template would
/// not be wired, so nothing would fill them.
///
/// A placeholder belongs to a page's or a layout's template, which wires its Island in `islands { … }`. Embedding a
/// template that has one through `Markup` would lose that wiring (`Markup` keeps no type), and the page would return 500 on
/// its first render; with this bound it does not compile, at the call that embeds it. A page's view goes in the layout
/// with `PageBody::layout`, which wires the view's Islands and gives the layout the view as [`crate::PageMain`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` has Server Island placeholders (data-island), or is a whole document: it is not embedded in another template (`Markup::of`, `Markup::each`) or returned by a Server Island",
    label = "a template with a data-island placeholder, or a whole document",
    note = "a placeholder is wired only in a page's or a layout's template (`islands {{ … }}`): embedding it in `Markup` would lose the wiring",
    note = "to put a page's view in the layout, use `body.layout(f)`: `f` receives a `PageMain<View>` and puts `main.into_markup()` in the layout"
)]
pub trait EmbeddableTemplate: Template {}
impl EmbeddableTemplate for Markup {}

// A reference to a template is that template: it has the same placeholders and renders the same HTML. So
// `Markup::each(&rows)` takes the rows as they are, and a reference to a template with placeholders is refused, the error
// naming the template's type (#314; before, `&Row` was refused with a message about placeholders that `Row` did not have)
impl<T: Islands + ?Sized> Islands for &T {
    const PLACEHOLDER_NAMES: &'static [&'static str] = T::PLACEHOLDER_NAMES;
    const PAGE_LANGUAGE: u8 = T::PAGE_LANGUAGE;
    fn wire<K: crate::IslandWiring>(islands: &mut crate::IslandRegistry<K>) {
        T::wire(islands)
    }
}
impl<T: Template + ?Sized> Template for &T {
    fn __hermet_render(&self, out: &mut String) {
        (**self).__hermet_render(out)
    }

    fn __hermet_size_hint(&self) -> usize {
        (**self).__hermet_size_hint()
    }
}
impl<T: EmbeddableTemplate + ?Sized> EmbeddableTemplate for &T {}

/// Whether two placeholder lists share a name (in a `const` block: a page and its layout cannot both have one).
#[doc(hidden)]
pub const fn shared_placeholder_name(a: &[&str], b: &[&str]) -> Option<usize> {
    let mut i = 0;
    while i < a.len() {
        let mut j = 0;
        while j < b.len() {
            if str_eq(a[i], b[j]) {
                return Some(i);
            }
            j += 1;
        }
        i += 1;
    }
    None
}

const fn str_eq(a: &str, b: &str) -> bool {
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

/// A page body that is rendered and closed: a whole HTML document (2026-11-26).
///
/// `PageBody::map(f)` makes it, and only when `f` returns a whole document (`DocumentTemplate`: the site's layout). It is
/// what `PageBody` holds by default (`PageBody` is `PageBody<Closed>`), and the view of a page registered from a
/// `PageBody` (`PageAt<D, Closed>`). It cannot be made outside Hermet, so a `load` that returns rendered `Markup`, or a
/// `.map(f)` whose `f` returns a fragment, does not become one. It is not a `Template`: it cannot be put inside another
/// template.
pub struct Closed(pub(crate) Markup);
impl DocumentTemplate for Closed {}

/// A marker that keeps `TextValue`, `AttrValue` and `SrcsetValue` from being implemented outside Hermet (sealed trait).
/// This mod is not public, so a site crate cannot implement `Sealed`, and therefore cannot implement any of them.
mod sealed {
    pub trait Sealed {}
}

/// A value that can be inserted into element content. Only Hermet can implement it (plan 10.3).
///
/// Implementing it for a site type is a compile error:
///
/// ```compile_fail,E0277
/// struct Raw(String);
/// impl hermet::TextValue for Raw {
///     fn write_text(&self, out: &mut String) { out.push_str(&self.0) }
/// }
/// ```
///
/// ```compile_fail,E0277
/// struct Raw(String);
/// impl hermet::AttrValue for Raw {
///     fn write_attr(&self, out: &mut String) { out.push_str(&self.0) }
/// }
/// ```
///
/// `write_text` receives the output string directly, so if it could be implemented from outside, unescaped values could be inserted
/// (a loophole even though the build stops hand-written `impl Template`). Convert site-specific types to `String` or a number
/// before putting them in a template field.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as template text",
    label = "expected text, an integer, `Markup`, `TrustedHtml` or a layout's `PageMarkup`",
    note = "for a component, give the field type `Markup` and fill it with `Markup::of(&component)`"
)]
pub trait TextValue: sealed::Sealed {
    fn write_text(&self, out: &mut String);
}

/// A value that can be inserted into a quoted attribute value. Only Hermet can implement it (for the same reason as `TextValue`).
pub trait AttrValue: sealed::Sealed {
    fn write_attr(&self, out: &mut String);
}

impl sealed::Sealed for str {}
impl sealed::Sealed for String {}
impl<T: sealed::Sealed + ?Sized> sealed::Sealed for &T {}
impl sealed::Sealed for Markup {}
impl sealed::Sealed for TrustedHtml {}
impl sealed::Sealed for PageMarkup {}

pub fn escape_text(s: &str, out: &mut String) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let escaped = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => continue,
        };
        if last < i {
            out.push_str(&s[last..i]);
        }
        out.push_str(escaped);
        last = i + 1;
    }
    if last < bytes.len() {
        out.push_str(&s[last..]);
    }
}

pub fn escape_attr(s: &str, out: &mut String) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let escaped = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        if last < i {
            out.push_str(&s[last..i]);
        }
        out.push_str(escaped);
        last = i + 1;
    }
    if last < bytes.len() {
        out.push_str(&s[last..]);
    }
}

impl TextValue for str {
    fn write_text(&self, out: &mut String) {
        escape_text(self, out);
    }
}
impl AttrValue for str {
    fn write_attr(&self, out: &mut String) {
        escape_attr(self, out);
    }
}
impl TextValue for String {
    fn write_text(&self, out: &mut String) {
        escape_text(self, out);
    }
}
impl AttrValue for String {
    fn write_attr(&self, out: &mut String) {
        escape_attr(self, out);
    }
}
impl<T: TextValue + ?Sized> TextValue for &T {
    fn write_text(&self, out: &mut String) {
        (**self).write_text(out);
    }
}
impl<T: AttrValue + ?Sized> AttrValue for &T {
    fn write_attr(&self, out: &mut String) {
        (**self).write_attr(out);
    }
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl sealed::Sealed for $t {}
        impl PlaceholderContent for $t {}
        impl TextValue for $t {
            fn write_text(&self, out: &mut String) {
                let _ = ::std::fmt::Write::write_fmt(out, format_args!("{self}"));
            }
        }
        impl AttrValue for $t {
            fn write_attr(&self, out: &mut String) {
                let _ = ::std::fmt::Write::write_fmt(out, format_args!("{self}"));
            }
        }
    )*};
}
numbers!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

/// Rendered HTML. Written into content without escaping.
///
/// It can only be created by rendering a template, never from a string (plan 10.3:
/// "types that skip escaping can only be created in fixed places inside Hermet").
/// It cannot be inserted into attribute values (it does not implement AttrValue).
pub struct Markup(String);

impl Markup {
    #[cfg(feature = "markdown")]
    pub(crate) fn markdown_images(
        body: &TrustedHtml,
        select: impl FnMut(&str) -> Option<crate::markdown::Image>,
    ) -> Result<Self, String> {
        crate::markdown::images::render(body, select).map(Markup)
    }

    /// Renders a component or a Client Island. A template with Server Island placeholders is refused ([`EmbeddableTemplate`]).
    pub fn of<T: EmbeddableTemplate>(template: &T) -> Self {
        Markup(template.to_html())
    }

    /// Renders a template whose Server Islands Hermet has wired (a page's view or its layout). Only inside Hermet: the
    /// public `of` refuses a template with placeholders.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn wired<T: Template>(template: &T) -> Self {
        Markup(template.to_html())
    }

    /// Repetition (option A of plan 10.2). Row templates are laid out in Rust. The items can be templates or references to
    /// them (`Markup::each(&rows)`). A template with Server Island placeholders is refused ([`EmbeddableTemplate`]): the
    /// same placeholder would appear once per item.
    pub fn each<T: EmbeddableTemplate>(items: impl IntoIterator<Item = T>) -> Self {
        let mut iter = items.into_iter();
        let Some(first) = iter.next() else {
            return Markup::empty();
        };
        let cap = first
            .__hermet_size_hint()
            .saturating_mul(iter.size_hint().0.saturating_add(1));
        // One large Markup followed by many small ones can overestimate the
        // output by orders of magnitude. Bound only the speculative reservation.
        let mut out = String::with_capacity(cap.min(64 * 1024));
        first.__hermet_render(&mut out);
        drop(first);
        for item in iter {
            item.__hermet_render(&mut out);
        }
        Markup(out)
    }

    pub fn empty() -> Self {
        Markup(String::new())
    }

    /// Structured data for search engines (schema.org), as a JSON-LD data block: `<script type="application/ld+json">`
    /// with `value` serialized inside. Put it in a field of the view and write the field in the template, in `<head>`
    /// or in the body; a page can have more than one.
    ///
    /// ```ignore
    /// let data = Markup::json_ld(&serde_json::json!({
    ///     "@context": "https://schema.org",
    ///     "@type": "Product",
    ///     "name": product.name,
    /// }))?;
    /// ```
    ///
    /// `value` is anything that serializes (`serde::Serialize`): a `serde_json::json!` value, or a type of the site
    /// with `#[derive(Serialize)]`. Hermet has no types for schema.org.
    ///
    /// **A value cannot end the element.** `<`, `>` and `&` are written as `\u003c`, `\u003e` and `\u0026`, and the
    /// line separators U+2028 and U+2029 as `\u2028` and `\u2029`: a name that contains `</script>` or `<!--` stays
    /// inside the block, and a reader that parses the JSON gets the name back as it was. The browser does not run a
    /// data block, so the page's Content-Security-Policy is the same with it.
    ///
    /// **What is serialized is in the page's HTML, for everyone who gets the page**, also what the page does not
    /// show. Name the fields to publish (as in the example); do not pass a row of a database or a user's record as
    /// it is. Put the block in the page's shared HTML (the page's view, its layout, a component), made from the same
    /// data as the content it describes. In a Server Island it would be added to the page by script, after the HTML
    /// was read, and a search engine may not see it.
    ///
    /// `Err` when `value` does not serialize (a map with a key that is not a string, a `Serialize` of the site that fails).
    pub fn json_ld<T: serde::Serialize + ?Sized>(value: &T) -> crate::Result<Self> {
        let json = serde_json::to_string(value).map_err(|e| {
            worker::Error::RustError(format!(
                "Markup::json_ld: the value does not serialize: {e}"
            ))
        })?;
        let mut out = String::with_capacity(json.len() + 44);
        out.push_str("<script type=\"application/ld+json\">");
        // JSON has these characters only inside strings, where a \uXXXX escape means the same character
        for c in json.chars() {
            match c {
                '<' => out.push_str("\\u003c"),
                '>' => out.push_str("\\u003e"),
                '&' => out.push_str("\\u0026"),
                '\u{2028}' => out.push_str("\\u2028"),
                '\u{2029}' => out.push_str("\\u2029"),
                c => out.push(c),
            }
        }
        out.push_str("</script>");
        Ok(Markup(out))
    }

    /// Takes out the rendered HTML. Used only inside Hermet.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn into_html(self) -> String {
        self.0
    }
}

/// Rendered HTML can also be returned as a template as is (a Server Island's `render` can return content chosen by a branch
/// without wrapping it in a `{body}`-only template. Added 2026-11-20 while investigating D8). `Markup` can only be created by rendering
/// a template, so the escaping guarantee does not change.
impl Template for Markup {
    fn __hermet_render(&self, out: &mut String) {
        out.push_str(&self.0);
    }

    fn __hermet_size_hint(&self) -> usize {
        self.0.len()
    }
}

impl TextValue for Markup {
    fn write_text(&self, out: &mut String) {
        out.push_str(&self.0);
    }
}

/// Trusted HTML (plan 10.3, D29). Inserted into element content without escaping.
///
/// In a Worker, only `Shared` can create it (a column read from the shared-data D1, or a value of a shared-data KV). At
/// build time, a render program creates it from HTML it has made (`hermet::built_html`, which the Worker's Wasm does not have).
/// Every creation runs the allow-list check (`hermet_syntax::validate_trusted_html`); if it fails, nothing is created.
/// It cannot be created from `Deps`, `Session`, forms, or APIs.
/// It cannot be inserted into attribute values (it does not implement `AttrValue`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedHtml(String);

impl TrustedHtml {
    /// Checks and creates. Only called inside Hermet (`Shared`, and `built_html` at build time).
    pub(crate) fn checked(html: String) -> Result<TrustedHtml, String> {
        hermet_syntax::validate_trusted_html(&html)?;
        Ok(TrustedHtml(html))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TextValue for TrustedHtml {
    fn write_text(&self, out: &mut String) {
        out.push_str(&hermet_syntax::base_path::trusted_html(
            crate::__base_path(),
            &self.0,
        ));
    }
}

/// A page's view, rendered for the layout's main content (`PageMain::into_markup`; 2026-11-27). It goes only in a layout
/// document, and not inside a Server Island placeholder (`data-island`): the page's own placeholders are in it, and a
/// placeholder's content is replaced when its Island arrives. `hermet::template!` checks both where it is interpolated
/// ([`PlaceholderContent`]).
///
/// Rendered `Markup` (which has no placeholders) can be made into one (`.into()`), for a layout that a plain-data page
/// also uses; the other way is not possible.
pub struct PageMarkup(pub(crate) Markup);

impl From<Markup> for PageMarkup {
    fn from(markup: Markup) -> Self {
        PageMarkup(markup)
    }
}

impl TextValue for PageMarkup {
    fn write_text(&self, out: &mut String) {
        self.0.write_text(out);
    }
}

/// What may be interpolated where a Server Island placeholder's content is, or into a fragment (2026-11-27): every value
/// except the page's own HTML ([`PageMarkup`]). `hermet::template!` requires it of each field interpolated as element content
/// inside a `data-island` element, and of every field of a template that is not a whole document.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as template content here",
    label = "expected text, an integer, `Markup` or `TrustedHtml`",
    note = "for a component, give the field type `Markup` and fill it with `Markup::of(&component)`",
    note = "text can be `str` or `String`. Integers can be `i8` through `i64`, `u8` through `u64`, `isize` or `usize`. References to accepted types also work",
    note = "`PageMarkup` is the page's HTML: it goes only in a layout document, outside any Server Island placeholder (data-island)"
)]
pub trait PlaceholderContent {}
impl PlaceholderContent for str {}
impl PlaceholderContent for String {}
impl<T: PlaceholderContent + ?Sized> PlaceholderContent for &T {}
impl PlaceholderContent for Markup {}
impl PlaceholderContent for TrustedHtml {}

/// Called by the code `hermet::template!` generates, for each field that must not hold the page's HTML ([`PlaceholderContent`]).
#[doc(hidden)]
#[inline(always)]
pub fn placeholder_content<T: PlaceholderContent + ?Sized>(_value: &T) {}

pub(crate) fn query_encode(text: &str, out: &mut String) {
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

/// A validated URL. Only this type can be inserted into attributes that take URLs (href, src, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url(String);

impl Url {
    /// A same-site path (starting with `/`). `//host` and `\` are refused.
    pub fn local(path: &str) -> Option<Url> {
        let ok = path.starts_with('/')
            && !path.starts_with("//")
            && !path.contains('\\')
            && !path.chars().any(char::is_control);
        ok.then(|| Url(path.to_string()))
    }

    /// An external https URL. Parsed with a URL parser (the url crate, which follows the WHATWG URL standard);
    /// only URLs with the https scheme, a host name, and no user name or password are accepted.
    /// What is stored is the form normalized by the parser (the same form browsers read).
    pub fn https(url: &str) -> Option<Url> {
        // Also check the form as written: it starts with lowercase https:// followed directly by a host name.
        // The URL standard accepts https:///a and reads it as "host a", but it is a typo, so it is refused
        let written_ok = url
            .strip_prefix("https://")
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'));
        if !written_ok
            || url.chars().any(|c| c.is_control() || c.is_whitespace())
            || url.contains('\\')
        {
            return None;
        }
        let parsed = url::Url::parse(url).ok()?;
        let ok = parsed.scheme() == "https"
            && parsed.host_str().is_some_and(|h| !h.is_empty())
            && parsed.username().is_empty()
            && parsed.password().is_none();
        ok.then(|| Url(parsed.to_string()))
    }

    /// A place on the same page: `Url::fragment("install")` is `#install`, for a table of contents, a "skip to the content"
    /// link, a link to a footnote. The name is the `id` of the element as it is written there. Two things in it are
    /// encoded so that the link reaches that `id`: `%` becomes `%25` (a browser that finds no element with the fragment as
    /// written decodes it, and `#節%41` would reach `節A`), and `:~:` becomes `:%7E:` (Chromium reads what follows `:~:`
    /// as a fragment directive, and `#part:~:notes` would reach `part`).
    /// Refused: an empty name, whitespace, control characters, `"` `'` `<` `>` `&` `` ` ``, and the characters that change
    /// the direction of text (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069).
    ///
    /// For links only: it names no page, so `Page::canonical` writes nothing for it and `Purge::Page` refuses it.
    pub fn fragment(name: &str) -> Option<Url> {
        // The same list as the id of trusted HTML refuses (hermet_syntax::fragment_name_ok)
        hermet_syntax::fragment_name_ok(name).then(|| {
            let mut out = format!("#{}", name.replace('%', "%25"));
            // Again while one is left: in `:~:~:` the second shares its first `:` with the first, and one pass leaves it
            while out.contains(":~:") {
                out = out.replace(":~:", ":%7E:");
            }
            Url(out)
        })
    }

    /// This URL with a query made of the pairs, each name and value percent-encoded (everything but letters, digits and
    /// `-._~`), so a value that holds `&`, `=`, `#` or a space stays one value. For the links a Server Island builds from
    /// the query it received (the next page, another order). `None` if the URL already has a query or a fragment. No
    /// pairs: the URL as it is.
    pub fn with_query(&self, pairs: &[(&str, &str)]) -> Option<Url> {
        if self.0.contains(['?', '#']) {
            return None;
        }
        let mut out = self.0.clone();
        for (i, (name, value)) in pairs.iter().enumerate() {
            out.push(if i == 0 { '?' } else { '&' });
            query_encode(name, &mut out);
            out.push('=');
            query_encode(value, &mut out);
        }
        Some(Url(out))
    }

    /// A path Hermet made (an image route's): it starts with `/` and has nothing that needs a check.
    pub(crate) fn from_site_path(path: String) -> Url {
        Url(path)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn write_attr_url(&self, out: &mut String) {
        escape_attr(
            &hermet_syntax::base_path::public_url(crate::__base_path(), &self.0),
            out,
        );
    }
}

/// The URL of one candidate of a `srcset`: a [`Url`] that a browser reads as one candidate and not as two. This type
/// and [`Srcset`] are what can be inserted into `srcset` of `<img>` and `<source>`.
///
/// ```ignore
/// logo_1x: SrcsetUrl::new(hermet::asset_url!("img/logo.png"))?,
/// logo_2x: SrcsetUrl::new(hermet::asset_url!("img/logo-2x.png"))?,
/// ```
///
/// ```html
/// <img src="{logo_1x}" srcset="{logo_1x} 1x, {logo_2x} 2x" width="141" height="40" alt="Hermet">
/// ```
///
/// It is also a `Url` (`Deref`), so the same field can fill `src`. A `Url` is not a `SrcsetUrl`: `srcset="{field}"` with a
/// field of type `Url` does not compile. This is the call that the template makes:
///
/// ```compile_fail,E0308
/// let mut out = String::new();
/// hermet::SrcsetUrl::write_srcset_url(&hermet::Url::local("/a.png").unwrap(), &mut out);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrcsetUrl(Url);

impl SrcsetUrl {
    /// `Err` when the URL contains ASCII whitespace or a comma, which separate the candidates of a `srcset`. Such a URL is
    /// refused and not encoded: a server may answer `%2C` with another resource than `,`. With `?` in a page's `load`, the
    /// page is answered 500 and not cached, and static generation stops. A URL of `hermet::asset_url!` has neither.
    pub fn new(url: Url) -> crate::Result<SrcsetUrl> {
        if url
            .0
            .contains(|c: char| c == ',' || c.is_ascii_whitespace())
        {
            return Err(worker::Error::RustError(format!("SrcsetUrl::new: the URL {:?} contains whitespace or a comma, which separate the candidates of a srcset", url.0)));
        }
        Ok(SrcsetUrl(url))
    }

    /// Called by the code `hermet::template!` generates.
    #[doc(hidden)]
    pub fn write_srcset_url(&self, out: &mut String) {
        self.0.write_attr_url(out);
    }
}

/// A whole `srcset`: the same image at several widths, from an [`ImageRoute`](crate::ImageRoute). It is the one value of the
/// attribute, with no descriptor after it:
///
/// ```html
/// <img src="{photo}" srcset="{photo_srcset}" sizes="(max-width: 600px) 100vw, 600px" alt="{caption}">
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srcset(Vec<(Url, u32)>);

impl Srcset {
    /// The URLs hold no whitespace and no comma (`ImageRoute` percent-encodes them).
    pub(crate) fn of_widths(candidates: Vec<(Url, u32)>) -> Srcset {
        Srcset(candidates)
    }
}

/// What fills `srcset="{field}"`, the only value of the attribute: a [`Srcset`], or the one candidate of a [`SrcsetUrl`].
/// Nothing else does, and only Hermet can implement it (for the same reason as `TextValue`):
///
/// ```compile_fail,E0277
/// let mut out = String::new();
/// hermet::SrcsetValue::write_srcset(&hermet::Url::local("/a.png").unwrap(), &mut out);
/// ```
///
/// ```compile_fail,E0277
/// struct Raw(String);
/// impl hermet::SrcsetValue for Raw {
///     fn write_srcset(&self, out: &mut String) { out.push_str(&self.0) }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot fill `srcset`",
    label = "not a `Srcset` or a `SrcsetUrl`",
    note = "an `ImageRoute` makes a `Srcset` of every declared width: `PHOTOS.srcset(key)?`",
    note = "for one URL, `SrcsetUrl::new(url)?`, with its descriptor in the template: `srcset=\"{{small}} 640w, {{large}} 1280w\"`"
)]
pub trait SrcsetValue: sealed::Sealed {
    #[doc(hidden)]
    fn write_srcset(&self, out: &mut String);
}

impl sealed::Sealed for SrcsetUrl {}
impl sealed::Sealed for Srcset {}

impl<T: SrcsetValue + ?Sized> SrcsetValue for &T {
    fn write_srcset(&self, out: &mut String) {
        (**self).write_srcset(out);
    }
}

// A field that holds the value behind one of these is written too, as a `Url` field is
macro_rules! srcset_behind {
    ($($t:ty),*) => {$(
        impl<T: SrcsetValue> sealed::Sealed for $t {}
        impl<T: SrcsetValue> SrcsetValue for $t {
            fn write_srcset(&self, out: &mut String) {
                (**self).write_srcset(out);
            }
        }
    )*};
}
srcset_behind!(Box<T>, std::rc::Rc<T>, std::sync::Arc<T>);

impl<T: SrcsetValue + Clone> sealed::Sealed for std::borrow::Cow<'_, T> {}
impl<T: SrcsetValue + Clone> SrcsetValue for std::borrow::Cow<'_, T> {
    fn write_srcset(&self, out: &mut String) {
        (**self).write_srcset(out);
    }
}

impl SrcsetValue for SrcsetUrl {
    fn write_srcset(&self, out: &mut String) {
        self.write_srcset_url(out);
    }
}

impl SrcsetValue for Srcset {
    fn write_srcset(&self, out: &mut String) {
        for (i, (url, width)) in self.0.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            url.write_attr_url(out);
            out.push_str(&format!(" {width}w"));
        }
    }
}

impl std::ops::Deref for SrcsetUrl {
    type Target = Url;
    fn deref(&self) -> &Url {
        &self.0
    }
}

/// A same-site destination (for redirects). `Redirect::to` and `Flow::Redirect` accept only this type
/// (split out 2026-11-20 after review. Before, they took `Url`, so an external URL made with `Url::https` could go straight into Location).
///
/// A path starting with `/`; `//host` and `\` are refused, and only printable ASCII characters (0x21–0x7e) are allowed. Spaces, control characters,
/// and non-ASCII text such as Japanese are refused (they cannot be written in the Location header; pass a Japanese path percent-encoded).
/// A user-specified return destination, such as the login `next`, is accepted through this type. An external URL cannot get in by type:
///
/// ```compile_fail
/// let outside = hermet::Url::https("https://example.com/").unwrap();
/// let _ = hermet::Flow::Redirect(outside);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalUrl(String);

impl LocalUrl {
    pub fn new(path: &str) -> Option<LocalUrl> {
        let ok = path.starts_with('/')
            && !path.starts_with("//")
            && !path.contains('\\')
            && path.bytes().all(|b| (0x21..=0x7e).contains(&b));
        ok.then(|| LocalUrl(path.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Converts to a `Url` so it can also be used for links (href etc.).
    pub fn to_url(&self) -> Url {
        Url(self.0.clone())
    }
}

/// An external destination (for redirects). Accepted by `Redirect::external` and `Flow::RedirectExternal`.
/// For when the site decides the destination and passes it explicitly, such as a page URL returned by a payment service or an identity provider the site configured.
/// Hermet checks the form (https, has a host name, no user name or password). **Whether the destination can be trusted is up to the site**:
/// do not put a value the user sent (such as `next`) here as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalUrl(String);

impl ExternalUrl {
    /// Runs the same checks as `Url::https`.
    pub fn https(url: &str) -> Option<ExternalUrl> {
        Url::https(url).map(|u| ExternalUrl(u.0))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn to_url(&self) -> Url {
        Url(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    /// The base path of a site (Issue #625) is written where a URL goes into HTML, once, and by what the URL names.
    #[test]
    fn a_url_of_the_site_is_written_with_the_base_path() {
        use super::{SrcsetUrl, TextValue, TrustedHtml, Url};
        let written = |base, url: &Url| {
            crate::with_base_path(base, || {
                let mut out = String::new();
                url.write_attr_url(&mut out);
                out
            })
        };
        let local = |path| Url::local(path).unwrap();
        for (url, at_blog) in [
            (local("/"), "/blog/"),
            (local("/about?a=1&b=2#c"), "/blog/about?a=1&amp;b=2#c"),
            (local("/blog/history"), "/blog/blog/history"),
            (
                Url::https("https://example.com/about").unwrap(),
                "https://example.com/about",
            ),
            (Url::fragment("top").unwrap(), "#top"),
        ] {
            assert_eq!(written("/blog", &url), at_blog);
            // What the site's own code reads is the path of the site, wherever the site is
            let mut plain = String::new();
            super::escape_attr(url.as_str(), &mut plain);
            assert_eq!(written("", &url), plain);
        }
        crate::with_base_path("/products/blog", || {
            let mut out = String::new();
            SrcsetUrl::new(local("/a.png"))
                .unwrap()
                .write_srcset_url(&mut out);
            assert_eq!(out, "/products/blog/a.png");
            // Stored HTML is changed as it is shown, and what is stored stays
            let stored = TrustedHtml::checked("<a href=\"/products/10\">x</a>".into()).unwrap();
            let mut out = String::new();
            stored.write_text(&mut out);
            assert_eq!(out, "<a href=\"/products/blog/products/10\">x</a>");
            assert_eq!(stored.as_str(), "<a href=\"/products/10\">x</a>");
        });
    }

    /// `Markup::json_ld` (Issue #145): a data block that no value can end, and that parses back to the value.
    #[test]
    fn json_ld_is_a_data_block_that_a_value_cannot_end() {
        use super::{Markup, TextValue};
        let written = |value: &serde_json::Value| {
            let mut out = String::new();
            Markup::json_ld(value).unwrap().write_text(&mut out);
            out
        };
        let inside = |html: &str| {
            html.strip_prefix("<script type=\"application/ld+json\">")
                .and_then(|rest| rest.strip_suffix("</script>"))
                .map(str::to_string)
                .unwrap_or_else(|| panic!("{html}"))
        };
        assert_eq!(
            written(&serde_json::json!({ "@type": "Product", "name": "Tea" })),
            r#"<script type="application/ld+json">{"@type":"Product","name":"Tea"}</script>"#
        );
        // What could end the element, start a comment or a character reference, or end a line in older JavaScript
        let name = "a </script><script>alert(1)</script> <!-- b --> &amp; c \u{2028}d\u{2029} \"e\" \\ 日本語";
        let value = serde_json::json!({ "@context": "https://schema.org", "name": name, "<key>": ["<", ">", "&"] });
        let html = written(&value);
        let json = inside(&html);
        for c in ['<', '>', '&', '\u{2028}', '\u{2029}'] {
            assert!(!json.contains(c), "{c:?} in {json}");
        }
        assert!(json.contains(r"a \u003c/script\u003e\u003cscript\u003ealert(1)\u003c/script\u003e \u003c!-- b --\u003e \u0026amp; c \u2028d\u2029"), "{json}");
        // A reader of the JSON gets the value back as it was
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            value
        );
        // A type of the site, and a value that is not an object
        #[derive(serde::Serialize)]
        struct Crumb {
            name: &'static str,
            position: u32,
        }
        let mut out = String::new();
        Markup::json_ld(&[Crumb {
            name: "Home",
            position: 1,
        }])
        .unwrap()
        .write_text(&mut out);
        assert_eq!(inside(&out), r#"[{"name":"Home","position":1}]"#);
        // A value that does not serialize is an error, and nothing is written
        let keys: std::collections::BTreeMap<(u8, u8), u8> = [((1, 2), 3)].into();
        let why = Markup::json_ld(&keys)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            why.contains("Markup::json_ld: the value does not serialize"),
            "{why}"
        );
    }

    #[test]
    fn redirect_targets() {
        use super::{ExternalUrl, LocalUrl};
        for ok in [
            "/",
            "/laws",
            "/login?next=%2Flaw%2Fkenpo%2F1",
            "/a/b#c",
            "/law/%E6%86%B2",
        ] {
            assert_eq!(
                LocalUrl::new(ok).map(|u| u.as_str().to_string()).as_deref(),
                Some(ok)
            );
        }
        for ng in [
            "",
            "laws",
            "//evil.example/",
            "/\\evil",
            "https://evil.example/",
            "/a b",
            "/日本語",
            "/a\n",
            "/a\u{7f}",
            "javascript:alert(1)",
        ] {
            assert!(LocalUrl::new(ng).is_none(), "{ng:?}");
        }
        assert_eq!(
            ExternalUrl::https("https://pay.example/checkout?id=1")
                .unwrap()
                .as_str(),
            "https://pay.example/checkout?id=1"
        );
        for ng in [
            "/local",
            "http://pay.example/",
            "https://user:pw@pay.example/",
            "https:///a",
            "javascript:alert(1)",
            "https://pay.example/a b",
        ] {
            assert!(ExternalUrl::https(ng).is_none(), "{ng:?}");
        }
        assert_eq!(
            LocalUrl::new("/x").unwrap().to_url(),
            super::Url::local("/x").unwrap()
        );
    }

    #[test]
    fn markup_is_a_template() {
        // Rendered HTML can be returned as is (without a wrapper template). The content is output as is, not escaped twice
        struct Row {
            name: String,
        }
        impl super::Islands for Row {}
        impl super::EmbeddableTemplate for Row {}
        impl super::Template for Row {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<b>");
                super::TextValue::write_text(&self.name, out);
                out.push_str("</b>");
            }
        }
        let m = super::Markup::of(&Row { name: "<x>".into() });
        assert_eq!(super::Template::to_html(&m), "<b>&lt;x&gt;</b>");
        assert_eq!(super::Markup::of(&m).into_html(), "<b>&lt;x&gt;</b>");
        assert_eq!(super::Template::to_html(&super::Markup::empty()), "");
    }

    #[test]
    fn each_over_references() {
        // `Markup::each(&rows)` renders the rows as `Markup::each(rows)` does, and leaves them to the caller (#314)
        struct Row {
            name: String,
        }
        impl super::Islands for Row {}
        impl super::EmbeddableTemplate for Row {}
        impl super::Template for Row {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str("<li>");
                super::TextValue::write_text(&self.name, out);
                out.push_str("</li>");
            }
        }
        let rows = vec![Row { name: "a".into() }, Row { name: "<b>".into() }];
        let by_ref = super::Markup::each(&rows).into_html();
        assert_eq!(by_ref, "<li>a</li><li>&lt;b&gt;</li>");
        assert_eq!(super::Markup::each(rows.iter()).into_html(), by_ref);
        assert_eq!(super::Markup::each(rows).into_html(), by_ref);
        // A reference keeps the template's placeholders, so a template that has one is refused through a reference too
        struct Wired;
        impl super::Islands for Wired {
            const PLACEHOLDER_NAMES: &'static [&'static str] = &["cart"];
        }
        assert_eq!(<&Wired as super::Islands>::PLACEHOLDER_NAMES, ["cart"]);
    }

    use super::*;

    #[test]
    fn escapes() {
        let mut out = String::new();
        escape_text("<b>&\"'</b>", &mut out);
        assert_eq!(out, "&lt;b&gt;&amp;\"'&lt;/b&gt;");
        let mut out = String::new();
        escape_attr("\" onx='1' <&>", &mut out);
        assert_eq!(out, "&quot; onx=&#39;1&#39; &lt;&amp;&gt;");
    }

    #[test]
    fn escapes_utf8_and_edge_cases() {
        for (input, expected_text, expected_attr) in [
            ("", "", ""),
            ("plain ascii text", "plain ascii text", "plain ascii text"),
            ("日本語と絵文字🦀", "日本語と絵文字🦀", "日本語と絵文字🦀"),
            ("&<>\"'", "&amp;&lt;&gt;\"'", "&amp;&lt;&gt;&quot;&#39;"),
            (
                "第一条<a href=\"x\"> & '第二条'🦀",
                "第一条&lt;a href=\"x\"&gt; &amp; '第二条'🦀",
                "第一条&lt;a href=&quot;x&quot;&gt; &amp; &#39;第二条&#39;🦀",
            ),
            ("&leading", "&amp;leading", "&amp;leading"),
            ("trailing>", "trailing&gt;", "trailing&gt;"),
        ] {
            let mut text_out = String::new();
            escape_text(input, &mut text_out);
            assert_eq!(text_out, expected_text, "escape_text({input:?})");

            let mut attr_out = String::new();
            escape_attr(input, &mut attr_out);
            assert_eq!(attr_out, expected_attr, "escape_attr({input:?})");
        }
    }

    #[test]
    fn size_hint_preallocates_to_html_and_each() {
        struct Hinted(&'static str);
        impl super::Islands for Hinted {}
        impl super::EmbeddableTemplate for Hinted {}
        impl super::Template for Hinted {
            fn __hermet_render(&self, out: &mut String) {
                out.push_str(self.0);
            }
            fn __hermet_size_hint(&self) -> usize {
                64
            }
        }

        let item = Hinted("hi");
        assert_eq!(item.__hermet_size_hint(), 64);
        assert_eq!((&item).__hermet_size_hint(), 64);
        let rendered = item.to_html();
        assert_eq!(rendered, "hi");
        assert!(rendered.capacity() >= 64);

        let markup = Markup::of(&item);
        assert_eq!(markup.__hermet_size_hint(), 2);
        assert_eq!((&markup).__hermet_size_hint(), 2);

        let empty = Markup::each::<Hinted>([]).into_html();
        assert_eq!(empty, "");
        assert_eq!(empty.capacity(), 0);

        let items = [Hinted("a"), Hinted("b"), Hinted("c")];
        let each = Markup::each(&items).into_html();
        assert_eq!(each, "abc");
        assert!(each.capacity() >= 64 * 3);

        let large = Markup("x".repeat(8192));
        let items = std::iter::once(large).chain((0..1023).map(|_| Markup::empty()));
        let uneven = Markup::each(items).into_html();
        assert_eq!(uneven.len(), 8192);
        assert!(uneven.capacity() <= 64 * 1024);
    }

    #[test]
    fn trusted_html_only_after_check() {
        let ok =
            TrustedHtml::checked("<p>第一条　<a href=\"/law/x/2\">第二条</a></p>".into()).unwrap();
        let mut out = String::new();
        ok.write_text(&mut out);
        assert_eq!(out, "<p>第一条　<a href=\"/law/x/2\">第二条</a></p>");
        assert!(TrustedHtml::checked("<a href=\"java&#115;cript:alert(1)\">x</a>".into()).is_err());
        assert!(TrustedHtml::checked("<script>x</script>".into()).is_err());
    }

    #[test]
    fn a_query_is_built_with_every_value_encoded() {
        let base = Url::local("/tags/d1").unwrap();
        assert_eq!(
            base.with_query(&[("sort", "oldest"), ("page", "2")])
                .unwrap()
                .as_str(),
            "/tags/d1?sort=oldest&page=2"
        );
        // A value with & = # space or non-ASCII stays one value, and reads back as it was
        let odd = "a&b=c #d あ+";
        let built = base.with_query(&[("q", odd), ("page", "1")]).unwrap();
        assert_eq!(
            built.as_str(),
            "/tags/d1?q=a%26b%3Dc%20%23d%20%E3%81%82%2B&page=1"
        );
        let read = crate::island_query(built.as_str().split_once('?').unwrap().1, &["q", "page"]);
        assert_eq!((read.get("q"), read.get("page")), (Some(odd), Some("1")));
        // No pairs: unchanged. A URL that already has a query or a fragment is refused
        assert_eq!(base.with_query(&[]).unwrap(), base);
        assert!(Url::local("/a?x=1")
            .unwrap()
            .with_query(&[("y", "2")])
            .is_none());
        assert!(Url::local("/a#top")
            .unwrap()
            .with_query(&[("y", "2")])
            .is_none());
    }

    #[test]
    fn a_fragment_is_a_name_after_a_hash() {
        assert_eq!(Url::fragment("install").unwrap().as_str(), "#install");
        assert_eq!(Url::fragment("c-fn:1").unwrap().as_str(), "#c-fn:1");
        assert_eq!(
            Url::fragment("ストレージが2種類あった理由")
                .unwrap()
                .as_str(),
            "#ストレージが2種類あった理由"
        );
        for bad in [
            "",
            "a b",
            "a\tb",
            "a\nb",
            "a\u{3000}b",
            "a\"b",
            "a'b",
            "a<b",
            "a>b",
            "a&b",
            "a`b",
            "a\u{202E}b",
            "a\u{200F}b",
            "a\u{2066}b",
            "a\u{061C}b",
            "a\u{0}b",
        ] {
            assert!(Url::fragment(bad).is_none(), "{bad:?}");
        }
        // What a browser would read as something else than the id is encoded (checked in Chromium: each reaches its id)
        for (id, written) in [
            ("100%", "#100%25"),
            ("節%41", "#節%2541"),
            ("part:~:notes", "#part:%7E:notes"),
            ("a:~:b%20c", "#a:%7E:b%2520c"),
            ("a:~b", "#a:~b"),
            ("a:~:~:b", "#a:%7E:%7E:b"),
            ("a:~::~:b", "#a:%7E::%7E:b"),
        ] {
            assert_eq!(Url::fragment(id).unwrap().as_str(), written);
        }
        // No query after a fragment
        assert!(Url::fragment("top")
            .unwrap()
            .with_query(&[("y", "2")])
            .is_none());
        let mut out = String::new();
        Url::fragment("install").unwrap().write_attr_url(&mut out);
        assert_eq!(out, "#install");
    }

    #[test]
    fn url_rules() {
        assert!(Url::local("/products/1").is_some());
        for bad in [
            "products/1",
            "//evil.example/x",
            "javascript:alert(1)",
            "/a\\b",
            "/a\nb",
        ] {
            assert!(Url::local(bad).is_none(), "{bad}");
        }
        assert_eq!(
            Url::https("https://example.com/a?b=1").unwrap().as_str(),
            "https://example.com/a?b=1"
        );
        // The normalized form is stored (the same form browsers read)
        assert_eq!(
            Url::https("https://EXAMPLE.com").unwrap().as_str(),
            "https://example.com/"
        );
        assert_eq!(
            Url::https("https://例え.jp/").unwrap().as_str(),
            "https://xn--r8jz45g.jp/"
        );
        for bad in [
            "http://example.com",
            "https://",
            "https://?q=1",
            "https:///path",
            "https://a b",
            "https://user:pass@example.com/",
            "https://user@example.com/",
            "https:\\\\example.com",
            "javascript:alert(1)",
            "HTTPS://",
            "https://exa\tmple.com",
        ] {
            assert!(Url::https(bad).is_none(), "{bad}");
        }
    }
}
