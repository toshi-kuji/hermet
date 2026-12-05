//! The getting-started guide (static generation): `/guide` is its front page, and each chapter is a page of its own at
//! `/guide/{chapter}`. [`CHAPTERS`] is the one list: the URLs to generate, the contents on every page and the links to
//! the previous and the next chapter all come from it.

use hermet::{Markup, Result, RouteParams, Url};

use crate::components::guide::{self, PagerLink, TocGroup, TocItem};
use crate::components::SiteHeader;

/// A chapter: its URL is `/guide/{slug}`. `nav` is its name in the contents, `title` the heading of its page.
struct Chapter {
    slug: &'static str,
    nav: &'static str,
    title: &'static str,
    /// Index into [`GROUPS`]
    group: usize,
    body: fn() -> Markup,
}

const GROUPS: [&str; 3] = ["The big picture", "Hands-on", "When you need it"];

const CHAPTERS: [Chapter; 17] = [
    Chapter { slug: "about", nav: "About this guide", title: "About this guide", group: 0, body: || Markup::of(&guide::About) },
    Chapter { slug: "what", nav: "What Hermet is", title: "What Hermet is", group: 0, body: || Markup::of(&guide::What) },
    Chapter { slug: "how", nav: "How it works", title: "How it works", group: 0, body: || Markup::of(&guide::How) },
    Chapter { slug: "state", nav: "Where state lives", title: "Where state lives", group: 0, body: || Markup::of(&guide::State) },
    Chapter { slug: "setup", nav: "What you need", title: "What you need", group: 1, body: || Markup::of(&guide::Setup) },
    Chapter { slug: "first", nav: "Your first site", title: "Your first site", group: 1, body: || Markup::of(&guide::First) },
    Chapter { slug: "pages", nav: "Writing pages", title: "Writing pages", group: 2, body: || Markup::of(&guide::Pages) },
    Chapter { slug: "server", nav: "Server Islands", title: "Showing per-user content", group: 2, body: || Markup::of(&guide::Server) },
    Chapter { slug: "client", nav: "Client Islands", title: "Components that run in the browser", group: 2, body: || Markup::of(&guide::Client) },
    Chapter { slug: "forms", nav: "Forms and APIs", title: "Forms, APIs, and cache purge", group: 2, body: || Markup::of(&guide::Forms) },
    Chapter { slug: "members", nav: "Login and members-only pages", title: "Login and members-only pages", group: 2, body: || Markup::of(&guide::Members) },
    Chapter { slug: "static", nav: "Static files and static generation", title: "Static files and static generation", group: 2, body: || Markup::of(&guide::Static) },
    Chapter { slug: "deploy", nav: "Deploying", title: "Deploying", group: 2, body: || Markup::of(&guide::Deploy) },
    Chapter { slug: "trouble", nav: "Troubleshooting", title: "Troubleshooting", group: 2, body: || Markup::of(&guide::Trouble) },
    Chapter { slug: "changes", nav: "What will change", title: "What will change", group: 2, body: || Markup::of(&guide::Changes) },
    Chapter { slug: "more", nav: "What to read next", title: "What to read next", group: 2, body: || Markup::of(&guide::More) },
    Chapter { slug: "words", nav: "Glossary", title: "Glossary", group: 2, body: || Markup::of(&guide::Words) },
];

fn url(chapter: &Chapter) -> Url {
    Url::local(&format!("/guide/{}", chapter.slug)).expect("same-site path")
}

/// The contents: every group with its chapters. `current` is the slug of the chapter being read, if any.
fn toc(current: Option<&str>) -> Markup {
    Markup::each(GROUPS.iter().enumerate().map(|(index, name)| TocGroup {
        name,
        items: Markup::each(CHAPTERS.iter().filter(|c| c.group == index).map(|c| TocItem {
            href: url(c),
            title: c.nav,
            current: if current == Some(c.slug) { "page" } else { "false" },
        })),
    }))
}

/// `/guide`: what the guide is, and its contents.
pub struct Index {
    header: Markup,
    start: Url,
    toc: Markup,
}
hermet::template!(Index, "pages/guide/index.html");

pub fn index_paths() -> Vec<String> {
    vec!["/guide".to_string()]
}

pub async fn index(_params: RouteParams) -> Result<Option<Index>> {
    Ok(Some(Index { header: SiteHeader::markup(), start: url(&CHAPTERS[0]), toc: toc(None) }))
}

/// `/guide/{chapter}`: one chapter, with the contents beside it.
pub struct ChapterPage {
    header: Markup,
    title: &'static str,
    /// The last part of the page's own URL, for `og:url`
    slug: &'static str,
    description: String,
    toc: Markup,
    body: Markup,
    previous: Markup,
    next: Markup,
}
hermet::template!(ChapterPage, "pages/guide/chapter.html");

/// The URLs to generate: one per chapter
pub fn chapter_paths() -> Vec<String> {
    CHAPTERS.iter().map(|c| format!("/guide/{}", c.slug)).collect()
}

pub async fn chapter(params: RouteParams) -> Result<Option<ChapterPage>> {
    let slug = params.require("chapter")?;
    let Some(at) = CHAPTERS.iter().position(|c| c.slug == slug) else { return Ok(None) }; // 404
    let here = &CHAPTERS[at];
    // The first chapter has nothing before it and the last nothing after it
    let pager = |to: &'static str, label: &'static str, other: Option<&Chapter>| match other {
        Some(c) => Markup::of(&PagerLink { href: url(c), to, label, title: c.nav }),
        None => Markup::empty(),
    };
    Ok(Some(ChapterPage {
        header: SiteHeader::markup(),
        title: here.title,
        slug: here.slug,
        description: format!("Getting started with Hermet: {}.", here.title),
        toc: toc(Some(here.slug)),
        body: (here.body)(),
        previous: pager("previous", "Previous", at.checked_sub(1).map(|i| &CHAPTERS[i])),
        next: pager("next", "Next", CHAPTERS.get(at + 1)),
    }))
}

/// `llms-full.txt`: every chapter in the order of [`CHAPTERS`], as one Markdown file (`crate::llms`). It starts with the
/// heading and the summary of `public/llms.txt`, the index of the same chapters.
#[cfg(not(target_arch = "wasm32"))]
pub fn llms_full() -> std::result::Result<String, String> {
    use hermet::Template;
    let sections: Vec<crate::llms::Section> = CHAPTERS.iter().map(|c| crate::llms::Section { title: c.title, path: format!("/guide/{}", c.slug), html: (c.body)().to_html() }).collect();
    crate::llms::full(crate::llms::intro(include_str!("../../public/llms.txt")), &sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing of a chapter is lost on the way to llms-full.txt: every chapter is there once, and it has as many code
    /// samples and tables as the chapters' HTML.
    #[test]
    fn llms_full_holds_every_chapter() {
        use hermet::Template;
        let full = llms_full().unwrap();
        let html: String = CHAPTERS.iter().map(|c| (c.body)().to_html()).collect();
        for c in &CHAPTERS {
            assert_eq!(full.matches(&format!("\nSource: https://hermet.build/guide/{}\n", c.slug)).count(), 1, "{}", c.slug);
        }
        assert_eq!(full.lines().filter(|line| line.starts_with("## ")).count(), CHAPTERS.len());
        // A fence opens and closes: two lines per sample (none of the samples holds a fence itself)
        assert_eq!(full.lines().filter(|line| line.trim_start_matches(['>', ' ']).starts_with("```")).count(), 2 * html.matches("<pre").count());
        assert_eq!(full.lines().filter(|line| line.starts_with("| --- |")).count(), html.matches("<table").count());
        assert!(full.starts_with("# Hermet\n\n> Hermet is a Rust web framework"));
    }
}
