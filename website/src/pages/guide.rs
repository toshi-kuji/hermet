//! The getting-started guide (static generation): `/guide` is its front page, and each chapter is a page of its own at
//! `/guide/{chapter}`. [`CHAPTERS`] is the one list: the URLs to generate, the contents on every page and the links to
//! the previous and the next chapter all come from it.

use hermet::{context, Markup, Result, Url};

use crate::components::guide::{self, PagerLink, TocGroup, TocItem};
use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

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

/// The names of a chapter in one language, as in [`Chapter`].
#[derive(Clone, Copy)]
struct Text {
    nav: &'static str,
    title: &'static str,
    summary: &'static str,
}

/// The Japanese of each chapter, by slug: the words that replace the English in its HTML (`components/guide/translation.rs`).
/// The pages are generated at build time, so the Worker does not have them.
#[cfg(not(target_arch = "wasm32"))]
const JAPANESE: [(&str, &str); 22] = {
    macro_rules! words {
        ($($slug:literal)*) => { [$(($slug, include_str!(concat!("../components/guide/chapters/ja/", $slug, ".txt")))),*] };
    }
    words!("about" "what" "how" "state" "philosophy" "setup" "first" "pages" "components" "styles" "server" "client" "parts" "forms" "members" "static" "languages" "deploy" "trouble" "changes" "more" "words")
};

impl Chapter {
    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> &'static guide::translation::Words {
        use guide::translation::Words;
        static WORDS: std::sync::OnceLock<Vec<(&str, Words)>> = std::sync::OnceLock::new();
        let words = WORDS.get_or_init(|| {
            JAPANESE
                .iter()
                .map(|(slug, file)| {
                    (
                        *slug,
                        Words::read(file)
                            .unwrap_or_else(|why| panic!("chapters/ja/{slug}.txt: {why}")),
                    )
                })
                .collect()
        });
        &words
            .iter()
            .find(|(slug, _)| *slug == self.slug)
            .unwrap_or_else(|| panic!("{} has no Japanese in JAPANESE", self.slug))
            .1
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn nodes(&self) -> std::result::Result<&'static [crate::llms::Node], &'static str> {
        use hermet::Template;
        static NODES: [std::sync::OnceLock<std::result::Result<Vec<crate::llms::Node>, String>>;
            CHAPTERS.len()] = [const { std::sync::OnceLock::new() }; CHAPTERS.len()];
        let at = CHAPTERS
            .iter()
            .position(|c| c.slug == self.slug)
            .unwrap_or_else(|| panic!("{} is not in CHAPTERS", self.slug));
        NODES[at]
            .get_or_init(|| crate::llms::parse(&(self.body)().to_html()))
            .as_deref()
            .map_err(String::as_str)
    }

    fn text(&self, lang: Lang) -> Text {
        let english = Text {
            nav: self.nav,
            title: self.title,
            summary: self.summary,
        };
        match lang {
            Lang::En => english,
            #[cfg(not(target_arch = "wasm32"))]
            Lang::Ja => {
                let [nav, title, summary] = self
                    .words()
                    .names([self.nav, self.title, self.summary])
                    .unwrap_or_else(|why| panic!("chapters/ja/{}.txt: {why}", self.slug));
                Text {
                    nav,
                    title,
                    summary,
                }
            }
            #[cfg(target_arch = "wasm32")]
            Lang::Ja => english,
        }
    }

    /// The chapter's text. A text that has no Japanese, or a Japanese text the chapter no longer has, stops the build.
    #[cfg(test)]
    fn body(&self, lang: Lang) -> Markup {
        match lang {
            Lang::En => (self.body)(),
            Lang::Ja => {
                let nodes = self.nodes().expect("valid guide chapter");
                let (page, _) = self
                    .words()
                    .fill_nodes(nodes)
                    .unwrap_or_else(|why| panic!("chapters/ja/{}.txt: {why}", self.slug));
                page
            }
        }
    }

    fn path(&self) -> String {
        format!("/guide/{}", self.slug)
    }

    /// The link to this chapter from a page in `lang`, and its name there.
    fn link(&self, lang: Lang) -> (Url, &'static str) {
        (lang.at(&self.path()), self.text(lang).nav)
    }
}

const GROUPS: [&str; 3] = ["The big picture", "Hands-on", "When you need it"];
const GROUPS_JA: [&str; 3] = ["全体像", "作ってみる", "必要に応じて読む"];

const CHAPTERS: [Chapter; 22] = [
    Chapter { slug: "about", nav: "About this guide", title: "About this guide", summary: "Who the guide is for, what it assumes, where the library comes from, and the order to read the chapters in.", group: 0, body: || Markup::of(&guide::About) },
    Chapter { slug: "what", nav: "What Hermet is", title: "What Hermet is", summary: "What a Worker is, the four roles (Gate, Shared Renderer, Server Islands, Client Islands), and where each kind of data belongs: shared HTML, content per user, and state in the browser.", group: 0, body: || Markup::of(&guide::What) },
    Chapter { slug: "how", nav: "How it works", title: "How it works", summary: "The path of one request, step by step: the Gate, the Shared Renderer and its cache, and how a Server Island is added to the cached page.", group: 0, body: || Markup::of(&guide::How) },
    Chapter { slug: "state", nav: "Where state lives", title: "Where state lives", summary: "Which data the server keeps and which the browser keeps, and why most sites need no client-side store.", group: 0, body: || Markup::of(&guide::State) },
    Chapter { slug: "philosophy", nav: "Design philosophy", title: "Design philosophy", summary: "Why we designed Hermet this way and the questions we ask ourselves when considering a change.", group: 0, body: || Markup::of(&guide::Philosophy) },
    Chapter { slug: "setup", nav: "What you need", title: "What you need", summary: "The tools to install (Rust with the wasm32-unknown-unknown target, the hermet command), when each is needed, and how long the first run takes.", group: 1, body: || Markup::of(&guide::Setup) },
    Chapter { slug: "first", nav: "Your first site", title: "Your first site", summary: "Create a small site with `hermet new`, build it, view it locally or on Cloudflare, make your first change, and read the generated files.", group: 1, body: || Markup::of(&guide::First) },
    Chapter { slug: "pages", nav: "Writing pages", title: "Writing pages", summary: "Add a page: the template, its Rust type and its Load function, the route in the manifest, where files go, choosing the cache, shared data, template rules and layouts.", group: 2, body: || Markup::of(&guide::Pages) },
    Chapter { slug: "components", nav: "Writing a component", title: "Writing a component", summary: "Write a plain component (a badge, a row of a list) and put it into a page: its HTML, its Rust type and `hermet::template!`, `Markup::each` for a list and `Markup::of` for one, its CSS (scoped to its file), where the file goes, what the build stops, and what turns it into a Client Island or a Server Island.", group: 2, body: || Markup::of(&guide::Components) },
    Chapter { slug: "styles", nav: "Styles (CSS)", title: "Styles (CSS)", summary: "The CSS written in a component or a page is scoped to that file; site-wide CSS goes in `global.css`. Where CSS goes, what scoped means, which rule wins (the layers), styling a state with an attribute, what a file's CSS can have, and what the build stops.", group: 2, body: || Markup::of(&guide::Styles) },
    Chapter { slug: "server", nav: "Server Islands", title: "Showing per-user content", summary: "Show content that differs per user (a cart, a logged-in name) inside a cached page: the placeholder in the HTML and the function that renders it.", group: 2, body: || Markup::of(&guide::Server) },
    Chapter { slug: "client", nav: "Client Islands", title: "Components that run in the browser", summary: "Add behavior in the browser with a Custom Element: how to write one, how its JavaScript is served, using a library, loading the JavaScript only where or when it is needed, and the rules for the JavaScript.", group: 2, body: || Markup::of(&guide::Client) },
    Chapter { slug: "parts", nav: "Kinds of parts", title: "The kinds of parts, side by side", summary: "One table of the parts a site is made of (a part of one page, a plain component, a Server Island, a Client Island): what each is for, how it gets into the page, where its HTML and its type go, and whether it may have a `<script>`; which one to write, and why a part that only fills values has no `.rs` of its own.", group: 2, body: || Markup::of(&guide::Parts) },
    Chapter { slug: "forms", nav: "Forms and APIs", title: "Forms, APIs, and cache purge", summary: "Receive a form (303 redirect, or the page again with 422), check its input with declared rules, write GET and POST JSON APIs, purge cached pages after data changes, send email, hand work to a queue, call a model of Workers AI, keep state in a Durable Object, hold connections open in rooms (WebSocket routes), and limit requests.", group: 2, body: || Markup::of(&guide::Forms) },
    Chapter { slug: "members", nav: "Login and members-only pages", title: "Login and members-only pages", summary: "Sessions stored in KV, login and logout, pages for members only, different content per member type, and pages behind Cloudflare Access.", group: 2, body: || Markup::of(&guide::Members) },
    Chapter { slug: "static", nav: "Static files and static generation", title: "Static files and static generation", summary: "Images and fonts in `assets/`, files at a fixed URL in `public/`, rendering pages to HTML files at build time, and letting them open offline.", group: 2, body: || Markup::of(&guide::Static) },
    Chapter { slug: "languages", nav: "More than one language", title: "A site in more than one language", summary: "Serve each page at the path of each language (`/ja/…`): the languages as an enum, `.locales()` in the manifest, pages in some languages only, the language in a page's load, its template and its Server Islands, the redirect of a path without a language, and pages generated at build time in the languages each was written in.", group: 2, body: || Markup::of(&guide::Languages) },
    Chapter { slug: "deploy", nav: "Deploying", title: "Deploying", summary: "`hermet deploy` and what it does, checks before a deploy, modes for production and development, secrets, the session key, D1 migrations, build and deploy as separate CI steps, a domain of your own, canonical URLs and sitemap.xml.", group: 2, body: || Markup::of(&guide::Deploy) },
    Chapter { slug: "trouble", nav: "Troubleshooting", title: "Troubleshooting", summary: "Symptoms (a 500 response, a diagnostic from the build or from `hermet check`) with what to check and how to fix each.", group: 2, body: || Markup::of(&guide::Trouble) },
    Chapter { slug: "changes", nav: "What will change", title: "What will change", summary: "What in Hermet may still change, and how to move a site to a newer version (hermet update): where things stand for the configuration file, the file layout, static generation, the build tool, the API (names may change), security checks before deployment, deploy settings not supported yet, and experimental features.", group: 2, body: || Markup::of(&guide::Changes) },
    Chapter { slug: "more", nav: "What to read next", title: "What to read next", summary: "The README and each sample in the repository, with when to read it.", group: 2, body: || Markup::of(&guide::More) },
    Chapter { slug: "words", nav: "Glossary", title: "Glossary", summary: "The words the guide uses, each with a short definition.", group: 2, body: || Markup::of(&guide::Words) },
];

/// The contents: every group with its chapters. `current` is the slug of the chapter being read, if any.
fn toc(lang: Lang, current: Option<&str>) -> Markup {
    Markup::each(
        lang.pick(GROUPS, GROUPS_JA)
            .into_iter()
            .enumerate()
            .map(|(index, name)| TocGroup {
                name,
                items: Markup::each(CHAPTERS.iter().filter(|c| c.group == index).map(|c| {
                    let (href, title) = c.link(lang);
                    TocItem {
                        href,
                        title,
                        current: if current == Some(c.slug) {
                            "page"
                        } else {
                            "false"
                        },
                    }
                })),
            }),
    )
}

/// The version in the footers of the guide, the same words in every language.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `/guide`: what the guide is, and its contents.
pub struct Index {
    font_preload: Markup,
    header: Markup,
    path: String,
    start: Url,
    book_url: Url,
    other_book: Url,
    toc: Markup,
    description: &'static str,
    guide: &'static str,
    eyebrow: &'static str,
    title: &'static str,
    lead: &'static str,
    begin: &'static str,
    book_before: &'static str,
    book_link: &'static str,
    book_after: &'static str,
    other_code: &'static str,
    other_name: &'static str,
    parts_lead: &'static str,
    shared: &'static str,
    shared_text: &'static str,
    server_text: &'static str,
    client_text: &'static str,
    chapters: &'static str,
    foot: &'static str,
    version: &'static str,
    foot_end: &'static str,
    og_locale: &'static str,
    og_image: &'static str,
    og_alt: &'static str,
}
hermet::template!(Index, "pages/guide/index.html");

/// The words of the front page that are its text, by language.
struct IndexText {
    description: &'static str,
    title: &'static str,
    lead: &'static str,
    book_before: &'static str,
    book_link: &'static str,
    book_after: &'static str,
    parts_lead: &'static str,
    shared_text: &'static str,
    server_text: &'static str,
    client_text: &'static str,
}

pub async fn index(ctx: context::BundledPage<Lang>) -> Result<Option<Index>> {
    let lang = ctx.locale();
    let text = match lang {
        Lang::En => IndexText {
            description: "Getting started with Hermet: create a small site, view it in a browser, change it, and read about deploying, login and the other features when you need them.",
            title: "Getting started",
            lead: "Hermet is a framework for building websites in Rust that run on Cloudflare Workers. In this guide, you first create a small site, view it in a browser, and change one piece of text. You can read the steps for deploying, and features such as login, when you need them.",
            book_before: "New to Rust or Cloudflare? Start with the ",
            book_link: "Beginner’s Book",
            book_after: " for a step-by-step walkthrough.",
            parts_lead: "When you build a page, you can combine the following parts.",
            shared_text: "The HTML that is the same for everyone who views the same page. On a statute page, it holds the headings, the menu, the text of the statute and so on.",
            server_text: "A part that the server renders and adds on every request. Use it for things like the logged-in user's name or the number of items in the cart.",
            client_text: "A part that runs JavaScript in the browser. Use it for things like buttons that change a quantity.",
        },
        Lang::Ja => IndexText {
            description: "Hermetの入門ガイドです。小さなサイトを作ってブラウザで表示し、内容を変えてみます。デプロイの手順や、ログインなどの機能の説明は、必要になったときに読めます。",
            title: "Hermetをはじめる",
            lead: "Hermetは、Cloudflare Workersで動くWebサイトをRustで作るためのフレームワークです。このガイドでは、まず小さなサイトを作ってブラウザで表示し、文章を1か所変えてみます。デプロイの手順や、ログインなどの機能の説明は、必要になったときに読めます。",
            book_before: "RustやCloudflareが初めてなら、手順を追って進められる",
            book_link: "入門書",
            book_after: "から始めてください。",
            parts_lead: "ページを作るときは、次のパーツを組み合わせられます。",
            shared_text: "そのページを訪れるすべての人に共通のHTMLです。法令のページなら、見出し、メニュー、法令の本文などが入ります。",
            server_text: "サーバーがリクエストのたびに描画して加えるパーツです。ログイン中のユーザーの名前や、カート内の商品数などに使います。",
            client_text: "ブラウザでJavaScriptを動かすパーツです。数量を変えるボタンなどに使います。",
        },
    };
    let other = lang.pick(Lang::Ja, Lang::En);
    Ok(Some(Index {
        font_preload: FontPreload::markup(),
        header: SiteHeader::with_search(
            lang,
            lang.other("/guide"),
            Markup::of(&guide::Search::new(lang)),
        ),
        path: ctx.url().as_str().to_string(),
        start: CHAPTERS[0].link(lang).0,
        book_url: lang.at("/book/"),
        other_book: other.at("/book/"),
        other_code: other.pick("en", "ja"),
        other_name: other.pick("English", "日本語"),
        toc: toc(lang, None),
        og_locale: lang.og_locale(),
        og_image: lang.og_image(),
        og_alt: lang.og_alt(),
        guide: lang.pick("Hermet guide", "Hermetガイド"),
        eyebrow: lang.pick("Guide", "ガイド"),
        begin: lang.pick("Start reading", "最初から読む"),
        shared: lang.pick("Shared HTML", "共有HTML"),
        chapters: lang.pick("Chapters", "章の一覧"),
        foot: lang.pick(
            "Hermet: Getting started · The sources are the README and samples of ",
            "Hermetガイド · ",
        ),
        version: VERSION,
        foot_end: lang.pick(".", "のREADMEとサンプルをもとに書いています。"),
        description: text.description,
        title: text.title,
        lead: text.lead,
        book_before: text.book_before,
        book_link: text.book_link,
        book_after: text.book_after,
        parts_lead: text.parts_lead,
        shared_text: text.shared_text,
        server_text: text.server_text,
        client_text: text.client_text,
    }))
}

/// The URL a page in `lang` links to for the chapter `slug`.
pub fn chapter_url(lang: Lang, slug: &str) -> Url {
    CHAPTERS
        .iter()
        .find(|c| c.slug == slug)
        .expect("a chapter of the guide")
        .link(lang)
        .0
}

/// `/guide/{chapter}`: one chapter, with the contents beside it.
pub struct ChapterPage {
    font_preload: Markup,
    header: Markup,
    title: &'static str,
    /// The path of the page in its language, for `og:url`
    path: String,
    og_locale: &'static str,
    og_image: &'static str,
    og_alt: &'static str,
    guide: &'static str,
    guide_url: Url,
    chapters: &'static str,
    start: &'static str,
    foot: &'static str,
    version: &'static str,
    foot_end: &'static str,
    description: String,
    toc: Markup,
    // The words of the Copy button, and the name of a code sample (components/code_copy.html)
    copy: &'static str,
    copied: &'static str,
    selected: &'static str,
    sample: &'static str,
    sample_of: &'static str,
    body: Markup,
    outline: Markup,
    previous: Markup,
    next: Markup,
}
hermet::template!(ChapterPage, "pages/guide/chapter.html");

/// The URLs to generate: each chapter in each language
pub fn chapter_paths() -> Vec<String> {
    CHAPTERS
        .iter()
        .flat_map(|c| {
            Lang::ALL
                .iter()
                .map(|lang| lang.at(&c.path()).as_str().to_string())
        })
        .collect()
}

pub async fn chapter(ctx: context::BundledPage<Lang>) -> Result<Option<ChapterPage>> {
    let lang = ctx.locale();
    let slug = ctx.params().require("chapter")?;
    let Some(at) = CHAPTERS.iter().position(|c| c.slug == slug) else {
        return Ok(None);
    }; // 404
    let here = &CHAPTERS[at];
    let text = here.text(lang);
    // The first chapter has nothing before it and the last nothing after it
    let pager = |to: &'static str, label: &'static str, other: Option<&Chapter>| match other {
        Some(c) => {
            let (href, title) = c.link(lang);
            Markup::of(&PagerLink {
                href,
                to,
                label,
                title,
            })
        }
        None => Markup::empty(),
    };
    // Static generation runs natively. Keep the chapter parser out of the Worker.
    #[cfg(not(target_arch = "wasm32"))]
    let (body, outline) = {
        let nodes = here.nodes().expect("valid guide chapter");
        let (body, headings) = match lang {
            Lang::En => (
                (here.body)(),
                crate::llms::headings_from_nodes(nodes).expect("valid guide chapter"),
            ),
            Lang::Ja => here
                .words()
                .fill_nodes(nodes)
                .unwrap_or_else(|why| panic!("chapters/ja/{}.txt: {why}", here.slug)),
        };
        let outline =
            if headings.len() < 4 {
                Markup::empty()
            } else {
                let links = Markup::each(headings.into_iter().map(|(level, id, title)| {
                    guide::OutlineLink {
                        level,
                        href: Url::fragment(&id)
                            .expect("each heading in a long chapter needs an id"),
                        title,
                    }
                }));
                Markup::of(&guide::Outline {
                    title: lang.pick("On this page", "このページの目次"),
                    links,
                })
            };
        (body, outline)
    };
    #[cfg(target_arch = "wasm32")]
    let (body, outline) = ((here.body)(), Markup::empty());
    let other = lang.pick(Lang::Ja, Lang::En);
    let index = lang.link("/guide");
    Ok(Some(ChapterPage {
        font_preload: FontPreload::markup(),
        header: SiteHeader::with_search(
            lang,
            Some(other.at(&here.path())),
            Markup::of(&guide::Search::new(lang)),
        ),
        title: text.title,
        og_locale: lang.og_locale(),
        og_image: lang.og_image(),
        og_alt: lang.og_alt(),
        path: ctx.url().as_str().to_string(),
        guide: lang.pick("Hermet guide", "Hermetガイド"),
        start: lang.pick("Getting started", "ガイドの目次"),
        guide_url: index,
        chapters: lang.pick("Chapters", "前後の章"),
        foot: lang.pick(
            "Hermet: Getting started · The sources are the README and samples of ",
            "Hermetガイド · ",
        ),
        version: VERSION,
        foot_end: lang.pick(".", "のREADMEとサンプルをもとに書いています。"),
        description: text.summary.replace('`', ""),
        toc: toc(lang, Some(here.slug)),
        copy: lang.pick("Copy", "コピー"),
        copied: lang.pick("Copied", "コピーしました"),
        selected: lang.pick("Selected", "選択しました"),
        sample: lang.pick("Code sample", "コード例"),
        sample_of: lang.pick("{name} code sample", "{name}のコード例"),
        body,
        outline,
        previous: pager(
            "previous",
            lang.pick("Previous", "前の章"),
            at.checked_sub(1).map(|i| &CHAPTERS[i]),
        ),
        next: pager("next", lang.pick("Next", "次の章"), CHAPTERS.get(at + 1)),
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
    let groups: Vec<(&str, Vec<crate::llms::Entry>)> = GROUPS
        .iter()
        .enumerate()
        .map(|(index, name)| {
            (
                *name,
                CHAPTERS
                    .iter()
                    .filter(|c| c.group == index)
                    .map(|c| crate::llms::Entry {
                        name: c.nav,
                        path: format!("/guide/{}", c.slug),
                        summary: c.summary,
                    })
                    .collect(),
            )
        })
        .collect();
    crate::llms::index(LLMS_INDEX, &groups)
}

/// `llms-full.txt`: every chapter in the order of [`CHAPTERS`], as one Markdown file (`crate::llms`). It starts with the
/// heading and the summary of `llms.txt`.
#[cfg(not(target_arch = "wasm32"))]
pub fn llms_full() -> std::result::Result<String, String> {
    let sections: Vec<crate::llms::NodeSection<'_>> = CHAPTERS
        .iter()
        .map(|c| {
            let path = c.path();
            let nodes = c.nodes().map_err(|why| format!("{path}: {why}"))?;
            Ok(crate::llms::NodeSection {
                title: c.title,
                path,
                nodes,
            })
        })
        .collect::<std::result::Result<_, String>>()?;
    crate::llms::full_from_nodes(crate::llms::intro(LLMS_INDEX)?, &sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of every chapter in each language, with a name for a message.
    fn texts() -> impl Iterator<Item = (String, String)> {
        use hermet::Template;
        CHAPTERS.iter().flat_map(|c| {
            Lang::ALL
                .iter()
                .map(|lang| (format!("{} ({lang:?})", c.slug), c.body(*lang).to_html()))
        })
    }

    /// The Japanese page is the English one with other words: the same elements with the same ids and links (a link to a
    /// page of the site goes to its Japanese version), and the same code in its sentences.
    #[test]
    fn japanese_chapters_have_the_same_parts() {
        use hermet::Template;
        fn parts(nodes: &[crate::llms::Node], blocks: &mut Vec<String>, inline: &mut Vec<String>) {
            for node in nodes {
                let crate::llms::Node::Element {
                    tag,
                    attrs,
                    children,
                } = node
                else {
                    continue;
                };
                if tag == "span" && attrs.len() == 1 && attrs[0].0 == "lang" {
                    parts(children, blocks, inline);
                    continue;
                }
                let attrs: String = attrs
                    .iter()
                    .filter(|(name, _)| {
                        !matches!(
                            name.as_str(),
                            "data-label" | "aria-label" | "lang" | "hreflang"
                        )
                    })
                    .map(|(name, value)| match name.as_str() {
                        "data-file" => " data-file".to_string(), // the CSS reads that it is there, not its value
                        _ => format!(" {name}={}", value.strip_prefix("/ja").unwrap_or(value)),
                    })
                    .collect();
                match (tag.as_str(), children.as_slice()) {
                    ("code" | "span", [crate::llms::Node::Text(code)])
                        if !attrs.contains("doc-file") =>
                    {
                        inline.push(format!("{tag}{attrs} {code}"))
                    }
                    ("a" | "strong" | "b", _) => inline.push(format!("{tag}{attrs}")),
                    _ => blocks.push(format!("{tag}{attrs}")),
                }
                if tag == "pre" {
                    continue; // tests/languages.mjs compares the code samples
                }
                parts(children, blocks, inline);
            }
        }
        for c in &CHAPTERS {
            let [(en, mut en_inline), (ja, mut ja_inline)] = [Lang::En, Lang::Ja].map(|lang| {
                let (mut blocks, mut inline) = (Vec::new(), Vec::new());
                parts(
                    &crate::llms::parse(&c.body(lang).to_html()).unwrap(),
                    &mut blocks,
                    &mut inline,
                );
                (blocks, inline)
            });
            assert_eq!(en, ja, "{}", c.slug);
            // The words of a sentence come in another order, and a name can be written twice
            en_inline.sort();
            en_inline.dedup();
            ja_inline.sort();
            ja_inline.dedup();
            assert_eq!(en_inline, ja_inline, "{}", c.slug);
        }
    }

    #[test]
    fn chapter_navigation_has_targets_and_mobile_table_labels() {
        for (name, html) in texts() {
            let headings = crate::llms::headings(&html).unwrap();
            if headings.len() >= 4 {
                for (_, id, title) in headings {
                    assert!(
                        !id.is_empty() && Url::fragment(&id).is_some(),
                        "{}: {title}",
                        name
                    );
                    assert_eq!(
                        html.matches(&format!(" id=\"{id}\"")).count(),
                        1,
                        "{}: {title}",
                        name
                    );
                }
            }
            assert_eq!(
                html.matches("<td").count(),
                html.matches("<td data-label=\"").count(),
                "{}",
                name
            );
        }
    }

    /// A chapter's title is the page's `<h1>`, so its first heading must be `<h2>` and no `<h3>` may precede an `<h2>`.
    #[test]
    fn chapter_headings_do_not_skip_h2() {
        for (name, html) in texts() {
            let mut seen_h2 = false;
            for (level, _, title) in crate::llms::headings(&html).unwrap() {
                match level {
                    "2" => seen_h2 = true,
                    "3" => assert!(seen_h2, "{}: <h3> appears before any <h2>: {title}", name),
                    other => panic!("{}: unexpected heading level {other}: {title}", name),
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
            assert_eq!(
                full.matches(&format!(
                    "\nSource: <https://hermet.build/guide/{}>\n",
                    c.slug
                ))
                .count(),
                1,
                "{}",
                c.slug
            );
        }
        assert_eq!(
            full.lines().filter(|line| line.starts_with("## ")).count(),
            CHAPTERS.len()
        );
        // A fence opens and closes: two lines per sample (none of the samples holds a fence itself)
        assert_eq!(
            full.lines()
                .filter(|line| line.trim_start_matches(['>', ' ']).starts_with("```"))
                .count(),
            2 * html.matches("<pre").count()
        );
        assert_eq!(
            full.lines()
                .filter(|line| line.starts_with("| --- |"))
                .count(),
            html.matches("<table").count()
        );
        assert!(full.starts_with("# Hermet\n\n> Hermet is a Rust web framework"));
        assert!(!full.contains("<!-- chapters -->"));
    }

    /// llms.txt lists every chapter once, in the order of the guide's contents, and every chapter says what it tells.
    #[test]
    fn llms_index_lists_every_chapter() {
        let index = llms_index().unwrap();
        let mut from = 0;
        for c in &CHAPTERS {
            assert!(
                c.summary.ends_with('.') && c.summary.len() > 40,
                "{}: {}",
                c.slug,
                c.summary
            );
            let line = format!(
                "\n- [{}](https://hermet.build/guide/{}): {}\n",
                c.nav, c.slug, c.summary
            );
            assert_eq!(index.matches(&line).count(), 1, "{}", c.slug);
            let at = index.find(&line).unwrap();
            assert!(at >= from, "{} is out of order", c.slug);
            from = at;
        }
        for group in GROUPS {
            assert_eq!(
                index.matches(&format!("\n## {group}\n")).count(),
                1,
                "{group}"
            );
        }
        assert!(
            index.contains("](https://hermet.build/llms-full.txt): ")
                && !index.contains("<!-- chapters -->")
        );
    }

    #[test]
    fn fill_nodes_headings_match_llms_headings_for_all_japanese_chapters() {
        use hermet::Template;
        for c in &CHAPTERS {
            let nodes = c.nodes().expect("valid guide chapter");
            let (markup, headings) = c.words().fill_nodes(nodes).unwrap();
            let from_html = crate::llms::headings(&markup.to_html()).unwrap();
            assert_eq!(headings, from_html, "{}", c.slug);
        }
    }

    #[test]
    fn llms_full_from_cached_nodes_matches_html_full() {
        use hermet::Template;
        let sections: Vec<crate::llms::Section> = CHAPTERS
            .iter()
            .map(|c| crate::llms::Section {
                title: c.title,
                path: c.path(),
                html: (c.body)().to_html(),
            })
            .collect();
        let expected =
            crate::llms::full(crate::llms::intro(LLMS_INDEX).unwrap(), &sections).unwrap();
        assert_eq!(llms_full().unwrap(), expected);
    }

    #[test]
    fn guide_generation_parses_each_chapter_at_most_once() {
        let run_build_pass = || {
            for c in &CHAPTERS {
                let nodes = c.nodes().expect("valid guide chapter");
                let _ = crate::llms::headings_from_nodes(nodes).unwrap();
                let _ = c.words().fill_nodes(nodes).unwrap();
            }
            let _ = llms_full().unwrap();
        };

        crate::llms::reset_parse_calls();
        run_build_pass();
        let first_pass = crate::llms::parse_calls();
        assert!(
            first_pass <= CHAPTERS.len(),
            "expected at most {} parses on first pass, got {first_pass}",
            CHAPTERS.len()
        );

        crate::llms::reset_parse_calls();
        run_build_pass();
        assert_eq!(
            crate::llms::parse_calls(),
            0,
            "expected 0 parses on second pass once chapter nodes are cached"
        );
    }
}
