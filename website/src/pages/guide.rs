//! The getting-started guide (static generation): `/guide` is its front page, and each chapter is a page of its own at
//! `/guide/{chapter}`. [`CHAPTERS`] is the one list: the URLs to generate, the contents on every page and the links to
//! the previous and the next chapter all come from it.

use hermet::{context, Markup, Result, Url};

use crate::components::guide::{self, PagerLink, TocGroup, TocItem};
use crate::components::{FontPreload, SiteHeader};

/// A chapter: its URL is `/guide/{slug}`. `nav` is its name in the contents, `title` the heading of its page.
/// `summary` says what the chapter tells, in one line that starts with the main point: it is the chapter's line in
/// `llms.txt` and the page's description (`<meta name="description">`, where the backticks of code are left out).
struct Chapter {
    slug: &'static str,
    nav: &'static str,
    title: &'static str,
    summary: &'static str,
    /// Index into [`GROUPS`]
    group: usize,
    body: fn() -> Markup,
}

const GROUPS: [&str; 3] = ["The big picture", "Hands-on", "When you need it"];

const CHAPTERS: [Chapter; 22] = [
    Chapter { slug: "about", nav: "About this guide", title: "About this guide", summary: "Who the guide is for, what it assumes, where the library comes from, and the order to read the chapters in.", group: 0, body: || Markup::of(&guide::About) },
    Chapter { slug: "what", nav: "What Hermet is", title: "What Hermet is", summary: "What a Worker is, the four roles (Gate, Shared Renderer, Server Islands, Client Islands), and where each kind of data belongs: shared HTML, content per user, and state in the browser.", group: 0, body: || Markup::of(&guide::What) },
    Chapter { slug: "how", nav: "How it works", title: "How it works", summary: "The path of one request, step by step: the Gate, the Shared Renderer and its cache, and how a Server Island is added to the cached page.", group: 0, body: || Markup::of(&guide::How) },
    Chapter { slug: "state", nav: "Where state lives", title: "Where state lives", summary: "Which data the server keeps and which the browser keeps, and why most sites need no client-side store.", group: 0, body: || Markup::of(&guide::State) },
    Chapter { slug: "philosophy", nav: "Design philosophy", title: "Design philosophy", summary: "The eight principles behind Hermet, with an example of each and where it stops, and questions to ask when you propose a change.", group: 0, body: || Markup::of(&guide::Philosophy) },
    Chapter { slug: "setup", nav: "What you need", title: "What you need", summary: "The tools to install (Rust with the wasm32-unknown-unknown target, the hermet command), when each is needed, and how long the first run takes.", group: 1, body: || Markup::of(&guide::Setup) },
    Chapter { slug: "first", nav: "Your first site", title: "Your first site", summary: "Create a small site with `hermet new`, build it, view it locally or on Cloudflare, make your first change, and read the generated files.", group: 1, body: || Markup::of(&guide::First) },
    Chapter { slug: "pages", nav: "Writing pages", title: "Writing pages", summary: "Add a page: the template, its Rust type and its Load function, the route in the manifest, where files go, choosing the cache, shared data, template rules and layouts.", group: 2, body: || Markup::of(&guide::Pages) },
    Chapter { slug: "components", nav: "Writing a component", title: "Writing a component", summary: "Write a plain component (a badge, a row of a list) and put it into a page: its HTML, its Rust type and `hermet::template!`, `Markup::each` for a list and `Markup::of` for one, its CSS (scoped to its file), where the file goes, what the build stops, and what turns it into a Client Island or a Server Island.", group: 2, body: || Markup::of(&guide::Components) },
    Chapter { slug: "styles", nav: "Styles (CSS)", title: "Styles (CSS)", summary: "The CSS written in a component or a page is scoped to that file; site-wide CSS goes in `global.css`. Where CSS goes, what scoped means, which rule wins (the layers), styling a state with an attribute, what a file's CSS can have, and what the build stops.", group: 2, body: || Markup::of(&guide::Styles) },
    Chapter { slug: "server", nav: "Server Islands", title: "Showing per-user content", summary: "Show content that differs per user (a cart, a logged-in name) inside a cached page: the placeholder in the HTML and the function that renders it.", group: 2, body: || Markup::of(&guide::Server) },
    Chapter { slug: "client", nav: "Client Islands", title: "Components that run in the browser", summary: "Add behavior in the browser with a Custom Element: how to write one, how its JavaScript is served, using a library, loading the JavaScript only where or when it is needed, and the rules for the JavaScript.", group: 2, body: || Markup::of(&guide::Client) },
    Chapter { slug: "parts", nav: "Kinds of parts", title: "The kinds of parts, side by side", summary: "One table of the parts a site is made of (a part of one page, a plain component, a Server Island, a Client Island): what each is for, how it gets into the page, where its HTML and its type go, and whether it may have a `<script>`; which one to write, and why a part that only fills values has no `.rs` of its own.", group: 2, body: || Markup::of(&guide::Parts) },
    Chapter { slug: "forms", nav: "Forms and APIs", title: "Forms, APIs, and cache purge", summary: "Receive a form (303 redirect, or the page again with 422), check its input with declared rules, write GET and POST JSON APIs, purge cached pages after data changes, send email, hand work to a queue, keep state in a Durable Object, hold connections open in rooms (WebSocket routes), and limit requests.", group: 2, body: || Markup::of(&guide::Forms) },
    Chapter { slug: "members", nav: "Login and members-only pages", title: "Login and members-only pages", summary: "Sessions stored in KV, login and logout, pages for members only, different content per member type, and pages behind Cloudflare Access.", group: 2, body: || Markup::of(&guide::Members) },
    Chapter { slug: "static", nav: "Static files and static generation", title: "Static files and static generation", summary: "Images and fonts in `static/`, files at a fixed URL in `public/`, rendering pages to HTML files at build time, and letting them open offline.", group: 2, body: || Markup::of(&guide::Static) },
    Chapter { slug: "languages", nav: "More than one language", title: "A site in more than one language", summary: "Serve each page at the path of each language (`/ja/…`): the languages as an enum, `.locales()` in the manifest, pages in some languages only, the language in a page's load, its template and its Server Islands, the redirect of a path without a language, and pages generated at build time in the languages each was written in.", group: 2, body: || Markup::of(&guide::Languages) },
    Chapter { slug: "deploy", nav: "Deploying", title: "Deploying", summary: "`hermet deploy` and what it does, checks before a deploy, modes for production and development, secrets, the session key, D1 migrations, build and deploy as separate CI steps, a domain of your own, canonical URLs and sitemap.xml.", group: 2, body: || Markup::of(&guide::Deploy) },
    Chapter { slug: "trouble", nav: "Troubleshooting", title: "Troubleshooting", summary: "Symptoms (a 500 response, a diagnostic from the build or from `hermet check`) with what to check and how to fix each.", group: 2, body: || Markup::of(&guide::Trouble) },
    Chapter { slug: "changes", nav: "What will change", title: "What will change", summary: "What in Hermet may still change, and how to move a site to a newer version (hermet update): where things stand for the configuration file, the file layout, static generation, the build tool, the API (names may change), security checks before deployment, deploy settings not supported yet, and experimental features.", group: 2, body: || Markup::of(&guide::Changes) },
    Chapter { slug: "more", nav: "What to read next", title: "What to read next", summary: "The README and each sample in the repository, with when to read it.", group: 2, body: || Markup::of(&guide::More) },
    Chapter { slug: "words", nav: "Glossary", title: "Glossary", summary: "The words the guide uses, each with a short definition.", group: 2, body: || Markup::of(&guide::Words) },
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
    font_preload: Markup,
    header: Markup,
    start: Url,
    toc: Markup,
}
hermet::template!(Index, "pages/guide/index.html");

pub async fn index() -> Result<Option<Index>> {
    Ok(Some(Index { font_preload: FontPreload::markup(), header: SiteHeader::with_search(Markup::of(&guide::Search)), start: url(&CHAPTERS[0]), toc: toc(None) }))
}

/// `/guide/{chapter}`: one chapter, with the contents beside it.
pub struct ChapterPage {
    font_preload: Markup,
    header: Markup,
    title: &'static str,
    /// The last part of the page's own URL, for `og:url`
    slug: &'static str,
    description: String,
    toc: Markup,
    body: Markup,
    outline: Markup,
    previous: Markup,
    next: Markup,
}
hermet::template!(ChapterPage, "pages/guide/chapter.html");

/// The URLs to generate: one per chapter
pub fn chapter_paths() -> Vec<String> {
    CHAPTERS.iter().map(|c| format!("/guide/{}", c.slug)).collect()
}

pub async fn chapter(ctx: context::BundledPage) -> Result<Option<ChapterPage>> {
    let slug = ctx.params().require("chapter")?;
    let Some(at) = CHAPTERS.iter().position(|c| c.slug == slug) else { return Ok(None) }; // 404
    let here = &CHAPTERS[at];
    // The first chapter has nothing before it and the last nothing after it
    let pager = |to: &'static str, label: &'static str, other: Option<&Chapter>| match other {
        Some(c) => Markup::of(&PagerLink { href: url(c), to, label, title: c.nav }),
        None => Markup::empty(),
    };
    let body = (here.body)();
    // Static generation runs natively. Keep the chapter parser out of the Worker.
    #[cfg(not(target_arch = "wasm32"))]
    let outline = {
        use hermet::Template;
        let headings = crate::llms::headings(&body.to_html()).expect("valid guide chapter");
        if headings.len() < 4 {
            Markup::empty()
        } else {
            let links = Markup::each(headings.into_iter().map(|(level, id, title)| guide::OutlineLink {
                level,
                href: Url::fragment(&id).expect("each heading in a long chapter needs an id"),
                title,
            }));
            Markup::of(&guide::Outline { links })
        }
    };
    #[cfg(target_arch = "wasm32")]
    let outline = Markup::empty();
    Ok(Some(ChapterPage {
        font_preload: FontPreload::markup(),
        header: SiteHeader::with_search(Markup::of(&guide::Search)),
        title: here.title,
        slug: here.slug,
        description: here.summary.replace('`', ""),
        toc: toc(Some(here.slug)),
        body,
        outline,
        previous: pager("previous", "Previous", at.checked_sub(1).map(|i| &CHAPTERS[i])),
        next: pager("next", "Next", CHAPTERS.get(at + 1)),
    }))
}

/// The site's own text for `llms.txt`: the heading and the summary before the chapters, the links to the README and the
/// samples after them. `<!-- chapters -->` on a line of its own is where the list of chapters goes.
#[cfg(not(target_arch = "wasm32"))]
const LLMS_INDEX: &str = include_str!("../llms_index.md");

/// `llms.txt`: the index of the guide for AI agents. The chapters come from [`CHAPTERS`], one line each with its
/// `summary`, under the names of [`GROUPS`]; the text around them is `src/llms_index.md`.
#[cfg(not(target_arch = "wasm32"))]
pub fn llms_index() -> std::result::Result<String, String> {
    let groups: Vec<(&str, Vec<crate::llms::Entry>)> =
        GROUPS.iter().enumerate().map(|(index, name)| (*name, CHAPTERS.iter().filter(|c| c.group == index).map(|c| crate::llms::Entry { name: c.nav, path: format!("/guide/{}", c.slug), summary: c.summary }).collect())).collect();
    crate::llms::index(LLMS_INDEX, &groups)
}

/// `llms-full.txt`: every chapter in the order of [`CHAPTERS`], as one Markdown file (`crate::llms`). It starts with the
/// heading and the summary of `llms.txt`.
#[cfg(not(target_arch = "wasm32"))]
pub fn llms_full() -> std::result::Result<String, String> {
    use hermet::Template;
    let sections: Vec<crate::llms::Section> = CHAPTERS.iter().map(|c| crate::llms::Section { title: c.title, path: format!("/guide/{}", c.slug), html: (c.body)().to_html() }).collect();
    crate::llms::full(crate::llms::intro(LLMS_INDEX)?, &sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_navigation_has_targets_and_mobile_table_labels() {
        use hermet::Template;
        for chapter in &CHAPTERS {
            let html = (chapter.body)().to_html();
            let headings = crate::llms::headings(&html).unwrap();
            if headings.len() >= 4 {
                for (_, id, title) in headings {
                    assert!(!id.is_empty() && Url::fragment(&id).is_some(), "{}: {title}", chapter.slug);
                    assert_eq!(html.matches(&format!(" id=\"{id}\"")).count(), 1, "{}: {title}", chapter.slug);
                }
            }
            assert_eq!(html.matches("<td").count(), html.matches("<td data-label=\"").count(), "{}", chapter.slug);
        }
    }

    /// A chapter's title is the page's `<h1>`, so its first heading must be `<h2>` and no `<h3>` may precede an `<h2>`.
    #[test]
    fn chapter_headings_do_not_skip_h2() {
        use hermet::Template;
        for chapter in &CHAPTERS {
            let html = (chapter.body)().to_html();
            let mut seen_h2 = false;
            for (level, _, title) in crate::llms::headings(&html).unwrap() {
                match level {
                    "2" => seen_h2 = true,
                    "3" => assert!(seen_h2, "{}: <h3> appears before any <h2>: {title}", chapter.slug),
                    other => panic!("{}: unexpected heading level {other}: {title}", chapter.slug),
                }
            }
        }
    }

    /// Nothing of a chapter is lost on the way to llms-full.txt: every chapter is there once, and it has as many code
    /// samples and tables as the chapters' HTML.
    #[test]
    fn llms_full_holds_every_chapter() {
        use hermet::Template;
        let full = llms_full().unwrap();
        let html: String = CHAPTERS.iter().map(|c| (c.body)().to_html()).collect();
        for c in &CHAPTERS {
            assert_eq!(full.matches(&format!("\nSource: <https://hermet.build/guide/{}>\n", c.slug)).count(), 1, "{}", c.slug);
        }
        assert_eq!(full.lines().filter(|line| line.starts_with("## ")).count(), CHAPTERS.len());
        // A fence opens and closes: two lines per sample (none of the samples holds a fence itself)
        assert_eq!(full.lines().filter(|line| line.trim_start_matches(['>', ' ']).starts_with("```")).count(), 2 * html.matches("<pre").count());
        assert_eq!(full.lines().filter(|line| line.starts_with("| --- |")).count(), html.matches("<table").count());
        assert!(full.starts_with("# Hermet\n\n> Hermet is a Rust web framework"));
        assert!(!full.contains("<!-- chapters -->"));
    }

    /// llms.txt lists every chapter once, in the order of the guide's contents, and every chapter says what it tells.
    #[test]
    fn llms_index_lists_every_chapter() {
        let index = llms_index().unwrap();
        let mut from = 0;
        for c in &CHAPTERS {
            assert!(c.summary.ends_with('.') && c.summary.len() > 40, "{}: {}", c.slug, c.summary);
            let line = format!("\n- [{}](https://hermet.build/guide/{}): {}\n", c.nav, c.slug, c.summary);
            assert_eq!(index.matches(&line).count(), 1, "{}", c.slug);
            let at = index.find(&line).unwrap();
            assert!(at >= from, "{} is out of order", c.slug);
            from = at;
        }
        for group in GROUPS {
            assert_eq!(index.matches(&format!("\n## {group}\n")).count(), 1, "{group}");
        }
        assert!(index.contains("](https://hermet.build/llms-full.txt): ") && !index.contains("<!-- chapters -->"));
    }
}
