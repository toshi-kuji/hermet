//! Questions and answers (static generation): `/faq`. `faq.html` is the page in every language, and the parts of it that
//! repeat are in `faq/`. The questions and their answers are in `faq/questions.rs`, in both languages side by side.

use hermet::{context, Markup, Result, Url};

use crate::components::text::{self, inline};
use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

mod questions;
use questions::{Question, Text, GROUPS};

pub struct Faq {
    font_preload: Markup,
    header: Markup,
    path: String,
    og_locale: &'static str,
    og_image: &'static str,
    og_alt: &'static str,
    title: &'static str,
    description: &'static str,
    heading: &'static str,
    intro: &'static str,
    skip: &'static str,
    questions_label: &'static str,
    links: Markup,
    answers: Markup,
    foot: &'static str,
    foot_end: &'static str,
}
hermet::template!(Faq, "pages/faq.html");

/// A heading of the list at the top, with a link to each of its questions.
struct Links {
    name: &'static str,
    links: Markup,
}
hermet::template!(Links, "pages/faq/links.html");

struct Link {
    href: Url,
    question: Markup,
}
hermet::template!(Link, "pages/faq/link.html");

/// The same heading below, with the answers.
struct Answers {
    name: &'static str,
    answers: Markup,
}
hermet::template!(Answers, "pages/faq/answers.html");

struct Answer {
    id: &'static str,
    href: Url,
    question: Markup,
    answer: Markup,
    more: Markup,
}
hermet::template!(Answer, "pages/faq/answer.html");

impl Question {
    fn text(&self, lang: Lang) -> Text {
        lang.pick(self.en, self.ja)
    }

    fn href(&self) -> Url {
        Url::fragment(self.id).expect("an id")
    }
}

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Faq>> {
    let lang = ctx.locale();
    Ok(Some(Faq {
        font_preload: FontPreload::markup(),
        header: SiteHeader::markup(lang, "/faq"),
        path: ctx.url().as_str().to_string(),
        og_locale: lang.og_locale(),
        og_image: lang.og_image(),
        og_alt: lang.og_alt(),
        title: lang.pick("Questions and answers · Hermet", "Q&A · Hermet"),
        description: lang.pick(
            "Short answers about Hermet: what it is for, how the cache and the Islands work, and the tools it needs.",
            "Hermetについての質問に短く答えます。向いているサイト、キャッシュとIslandの仕組み、必要なツールについてです。",
        ),
        heading: lang.pick("Questions and answers", "Q&A"),
        intro: lang.pick(
            "Short answers, one question at a time. The guide and the README hold the detail; each answer says where.",
            "質問ごとに短く答えます。詳しい説明はガイドとREADMEにあり、それぞれの答えの最後に案内があります。",
        ),
        skip: lang.pick("Skip to answers", "答えへスキップ"),
        questions_label: lang.pick("Questions", "質問の一覧"),
        links: Markup::each(GROUPS.iter().map(|group| Links {
            name: lang.pick(group.en, group.ja),
            links: Markup::each(group.questions.iter().map(|q| Link { href: q.href(), question: inline(lang, q.text(lang).question) })),
        })),
        answers: Markup::each(GROUPS.iter().map(|group| Answers {
            name: lang.pick(group.en, group.ja),
            answers: Markup::each(group.questions.iter().map(|q| {
                let text = q.text(lang);
                Answer {
                    id: q.id,
                    href: q.href(),
                    question: inline(lang, text.question),
                    answer: Markup::each(text.answer.iter().map(|block| block.markup(lang))),
                    more: text::more(lang, text.more),
                }
            })),
        })),
        foot: lang.pick("Hermet: Questions and answers · The sources are the README and samples of ", "Hermet: Q&A · "),
        foot_end: lang.pick(".", "のREADMEとサンプルをもとに書いています。"),
    }))
}
