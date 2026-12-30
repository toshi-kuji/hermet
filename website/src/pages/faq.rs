//! Questions and answers (static generation): `/faq`. `faq.html` is the document around the text. The questions and their
//! answers are an HTML file for each language (`faq/en.html`): one heading per question with an `id`, and a list of links
//! to them at the top.

use hermet::{context, Markup, Result};

use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

pub struct Faq {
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
hermet::template!(Faq, "pages/faq.html");

struct TextEn;
hermet::template!(TextEn, "pages/faq/en.html");

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Faq>> {
    let lang = ctx.locale();
    let (title, description, text) = match lang {
        Lang::En => ("Questions and answers · Hermet", "Short answers about Hermet: what it is for, how the cache and the Islands work, and the tools it needs.", Markup::of(&TextEn)),
        // Not translated yet. The manifest gives the page no URL in Japanese, and None stops the build if it does
        Lang::Ja => return Ok(None),
    };
    Ok(Some(Faq {
        font_preload: FontPreload::markup(),
        header: SiteHeader::markup(lang, "/faq"),
        path: ctx.url().as_str().to_string(),
        og_locale: lang.og_locale(),
        og_alt: lang.og_alt(),
        title,
        description,
        text,
        foot: lang.pick("Hermet: Questions and answers · The sources are the README and samples of ", "Hermet: Q&A · "),
        foot_end: lang.pick(".", "のREADMEとサンプルをもとに書いています。"),
    }))
}
