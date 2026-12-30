//! How Hermet handles caching, authentication and browser security (static generation): `/security`. `security.html` is the
//! document around the text, and the text is an HTML file for each language (`security/en.html`, `security/ja.html`).

use hermet::{context, Markup, Result};

use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

pub struct Security {
    font_preload: Markup,
    header: Markup,
    path: String,
    og_locale: &'static str,
    og_alt: &'static str,
    title: &'static str,
    description: &'static str,
    text: Markup,
    foot: &'static str,
    foot_end: &'static str,
}
hermet::template!(Security, "pages/security.html");

struct TextEn;
hermet::template!(TextEn, "pages/security/en.html");

struct TextJa;
hermet::template!(TextJa, "pages/security/ja.html");

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Security>> {
    let lang = ctx.locale();
    let (title, description, text) = match lang {
        Lang::En => ("Security · Hermet", "How Hermet handles caching, authentication, and browser security.", Markup::of(&TextEn)),
        Lang::Ja => ("セキュリティ · Hermet", "Hermetが、キャッシュ、認証、ブラウザのセキュリティをどう扱うかを説明します。", Markup::of(&TextJa)),
    };
    Ok(Some(Security {
        font_preload: FontPreload::markup(),
        header: SiteHeader::markup(lang, "/security"),
        path: ctx.url().as_str().to_string(),
        og_locale: lang.og_locale(),
        og_alt: lang.og_alt(),
        title,
        description,
        text,
        foot: lang.pick("Hermet: Security · The sources are the README and samples of ", "Hermet: セキュリティ · "),
        foot_end: lang.pick(".", "のREADMEとサンプルをもとに書いています。"),
    }))
}
