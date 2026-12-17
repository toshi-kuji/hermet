//! Pages whose `load` takes no language, on a site with languages. Whether such a page is one page per language is
//! the manifest's choice, not the `load`'s: it is, unless the manifest says `.unlocalized()`.

use hermet::{context, PageMain, PageMarkup, Result, Template};

pub struct StatusView {
    pub text: &'static str,
}
hermet::template!(StatusView, "pages/status.html");

/// A `load` as it is written today. In the manifest: `/status` with `.unlocalized()`, one page.
pub async fn load() -> Result<StatusView> {
    Ok(StatusView { text: "ok" })
}

/// A context without a type argument. In the manifest: `/plain`, one page per language.
pub async fn plain(_ctx: context::BundledPage) -> Result<StatusView> {
    Ok(StatusView { text: "plain" })
}

/// A page whose `load` takes no language, with a Server Island that does (`home::greeting`, a
/// `context::ServerIsland<Lang>`). In the manifest: `/notice`, one page per language.
pub struct NoticeView {
    text: &'static str,
}
hermet::template!(NoticeView, "pages/notice.html", islands { "greeting": crate::pages::home::greeting });

pub async fn notice() -> Result<NoticeView> {
    Ok(NoticeView { text: "notice" })
}

/// A fragment whose `load` takes no language, put in a layout that has a Server Island with the language.
pub struct FragmentView {
    text: &'static str,
}
hermet::template!(FragmentView, "pages/fragment.html");

pub async fn fragment() -> Result<FragmentView> {
    Ok(FragmentView { text: "in the layout" })
}

pub struct Frame {
    main: PageMarkup,
}
hermet::template!(Frame, "components/frame.html", islands { "frame_greeting": crate::pages::home::greeting });

pub fn frame<V: Template>(main: PageMain<V>) -> Frame {
    Frame { main: main.into_markup() }
}
