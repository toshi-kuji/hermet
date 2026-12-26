//! The book is a single bilingual Markdown folder. The two contents files
//! supply the part and chapter titles and the order of all sections.

use crate::components::{FontPreload, ThemeToggle};
use crate::manifest::Lang;
use hermet::{MarkdownEntry, MarkdownPage, Markup, Url};

#[cfg(not(target_arch = "wasm32"))]
mod figures;

// The native render program prepares the entire manuscript before rendering any page.
#[cfg(not(target_arch = "wasm32"))]
static FIGURES: std::sync::OnceLock<figures::Figures> = std::sync::OnceLock::new();

pub struct Book {
    title: String,
    path: String,
    description: &'static str,
    og_type: &'static str,
    og_locale: &'static str,
    og_image: &'static str,
    og_alt: &'static str,
    home: Url,
    contents: &'static str,
    tools_label: &'static str,
    other: Url,
    code: &'static str,
    language: &'static str,
    dark: Url,
    light: Url,
    theme: Markup,
    preload: Markup,
    main: Markup,
    skip: &'static str,
}
hermet::template!(Book, "pages/book.html");
struct Cover {
    illustration: Url,
    start: Url,
    label: &'static str,
    lead: &'static str,
    line1: &'static str,
    line2: &'static str,
    contents: &'static str,
    stats: &'static str,
    routes_label: &'static str,
    route1_label: &'static str,
    route1_title: &'static str,
    route1_desc: &'static str,
    route2_label: &'static str,
    route2_title: &'static str,
    route2_desc: &'static str,
    route3_label: &'static str,
    route3_title: &'static str,
    route3_k: &'static str,
    route3_guide: &'static str,
    route3_chapters: &'static str,
    route3_setup: &'static str,
    appendix_k: Url,
    chapter_10: Url,
    chapter_2: Url,
    toc: Markup,
}
hermet::template!(Cover, "pages/cover.html");
struct Volume {
    id: &'static str,
    label: &'static str,
    summary: &'static str,
}
hermet::template!(Volume, "pages/volume.html");
struct Part {
    volume: Markup,
    number: String,
    title: String,
    chapters: Markup,
}
hermet::template!(Part, "pages/part.html");
struct Appendices {
    title: String,
    list: Markup,
}
hermet::template!(Appendices, "pages/appendices.html");
struct Chapter {
    number: String,
    title: String,
    count: String,
    list: Markup,
}
hermet::template!(Chapter, "pages/chapter.html");
struct Section {
    url: Url,
    number: String,
    title: String,
}
hermet::template!(Section, "pages/section.html");
struct CurrentSection {
    url: Url,
    number: String,
    title: String,
}
hermet::template!(CurrentSection, "pages/section_current.html");
struct Reading {
    chapter: String,
    name: String,
    title: String,
    number: String,
    body: Markup,
    list: Markup,
    prev: Markup,
    next: Markup,
    home: Url,
    contents: &'static str,
    top: &'static str,
    sidebar_label: &'static str,
    sections_label: &'static str,
    pager_label: &'static str,
}
hermet::template!(Reading, "pages/reading.html");
struct Turn {
    url: Url,
    label: &'static str,
    title: String,
    rel: &'static str,
}
hermet::template!(Turn, "pages/turn.html");

fn url(s: &str) -> Url {
    Url::local(s).unwrap()
}
fn split(s: &str) -> (&str, &str) {
    s.split_once(" — ").or_else(|| s.split_once('　')).unwrap_or(("", s))
}
fn section(e: &MarkdownEntry, ja: bool) -> (&str, &str) {
    let title = e.title();
    if e.url().contains("review/") {
        return (
            if ja { "復習" } else { "Review" },
            title
                .split_once(" — ")
                .or_else(|| title.split_once(' '))
                .map_or(title, |v| v.1),
        );
    }
    if e.url().contains("/appendices/") {
        return if ja {
            title
                .strip_prefix("付録")
                .unwrap_or(title)
                .split_once(' ')
                .unwrap_or(("", title))
        } else {
            split(title.strip_prefix("Appendix ").unwrap_or(title))
        };
    }
    title.split_once(' ').unwrap_or(("", title))
}

fn outline(ja: bool) -> &'static str {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if ja {
            include_str!("../../../docs/beginners-book/ja/contents.md")
        } else {
            include_str!("../../../docs/beginners-book/en/contents.md")
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ja;
        ""
    }
}

fn chapter_titles(ja: bool) -> &'static [(&'static str, &'static str)] {
    static EN: std::sync::OnceLock<Vec<(&'static str, &'static str)>> = std::sync::OnceLock::new();
    static JA: std::sync::OnceLock<Vec<(&'static str, &'static str)>> = std::sync::OnceLock::new();
    let cache = if ja { &JA } else { &EN };
    cache.get_or_init(|| {
        outline(ja)
            .lines()
            .filter_map(|s| s.strip_prefix("### "))
            .map(split)
            .collect()
    })
}

// A chapter or the appendices are one contiguous run in contents.md.
fn folder_of_url(url: &str) -> &str {
    url.trim_end_matches('/')
        .rsplit('/')
        .nth(1)
        .expect("section in a chapter or appendices")
}

fn folder(entry: &MarkdownEntry) -> &str {
    folder_of_url(entry.url())
}

fn index_folder_ranges<'a>(
    urls: impl IntoIterator<Item = &'a str>,
) -> std::collections::HashMap<String, (usize, usize)> {
    let mut ranges = std::collections::HashMap::new();
    let mut current: Option<(&str, usize, usize)> = None;
    for (idx, url) in urls.into_iter().enumerate() {
        let key = folder_of_url(url);
        match current {
            Some((cur_key, start, len)) if cur_key == key => {
                current = Some((cur_key, start, len + 1));
            }
            Some((cur_key, start, len)) => {
                ranges.entry(cur_key.to_owned()).or_insert((start, len));
                current = Some((key, idx, 1));
            }
            None => {
                current = Some((key, idx, 1));
            }
        }
    }
    if let Some((cur_key, start, len)) = current {
        ranges.entry(cur_key.to_owned()).or_insert((start, len));
    }
    ranges
}

fn folder_ranges(
    ja: bool,
    entries: &[MarkdownEntry],
) -> &'static std::collections::HashMap<String, (usize, usize)> {
    static EN: std::sync::OnceLock<std::collections::HashMap<String, (usize, usize)>> =
        std::sync::OnceLock::new();
    static JA: std::sync::OnceLock<std::collections::HashMap<String, (usize, usize)>> =
        std::sync::OnceLock::new();
    let cache = if ja { &JA } else { &EN };
    cache.get_or_init(|| index_folder_ranges(entries.iter().map(MarkdownEntry::url)))
}

pub fn page(p: &MarkdownPage<Lang>) -> Book {
    let ja = p.locale() == Lang::Ja;
    let tr = |en: &'static str, jp: &'static str| if ja { jp } else { en };
    let home = tr("/book/", "/ja/book/");
    let contents = tr("Contents", "目次");
    let other = p
        .url_in(if ja { Lang::En } else { Lang::Ja })
        .expect("the book requires all languages");
    let outline = outline(ja);
    let entries = &p.pages()[1..];
    let list = |group: &[MarkdownEntry]| {
        Markup::each(group.iter().map(|e| {
            let (number, title) = section(e, ja);
            if e.url() == p.url() {
                Markup::of(&CurrentSection {
                    url: url(e.url()),
                    number: number.into(),
                    title: title.into(),
                })
            } else {
                Markup::of(&Section {
                    url: url(e.url()),
                    number: number.into(),
                    title: title.into(),
                })
            }
        }))
    };
    let description = tr(
        "Build a bookstore website, learn Rust along the way, and prepare to deploy on Cloudflare.",
        "ひだまり書店のサイトを作りながら、Rustを学びます。最初のHTMLから、Cloudflareでの公開準備まで。",
    );
    let cover = home == p.url();
    let main = if cover {
        let mut offset = 0;
        let mut ch = 0;
        let toc = Markup::each(outline.split("\n## ").skip(1).enumerate().map(|(idx, part)| {
            let (number, title) = split(part.lines().next().unwrap());
            let volume = match idx {
                0 => Some(Volume {
                    id: "vol-1",
                    label: tr("Volume 1 · Chapters 1–13", "第1巻・第1〜13章"),
                    summary: tr("Prepare your site for deployment and learn Hermet’s three display modes.", "公開の準備と、三つの表示方法を学びます。"),
                }),
                3 => Some(Volume {
                    id: "vol-2",
                    label: tr("Volume 2 · Chapters 14–28", "第2巻・第14〜28章"),
                    summary: tr(
                        "Test forms, storage, and login locally. Before going live with member data, review Chapters 38 and 40.",
                        "フォーム、データ保存、ログインを手元で検証します。会員情報を扱うサイトを公開する前に、第38章と第40章を確認してください。",
                    ),
                }),
                6 => Some(Volume {
                    id: "vol-3",
                    label: tr("Volume 3 · Chapters 29–40", "第3巻・第29〜40章"),
                    summary: tr("Choose topics in Part 7, then explore projects and operations.", "第7部の応用機能は必要な章を選べます。第8部は総合演習、第9部は運用です。"),
                }),
                _ => None,
            };
            if number.is_empty() {
                return Markup::of(&Appendices {
                    title: title.into(),
                    list: list(&entries[offset..]),
                });
            }
            let chapters = Markup::each(part.split("\n### ").skip(1).map(|chapter| {
                ch += 1;
                let n = chapter.lines().filter(|l| l.starts_with("- [")).count();
                let rows = list(&entries[offset..offset + n]);
                offset += n;
                Chapter {
                    number: format!("{ch:02}"),
                    title: split(chapter.lines().next().unwrap()).1.into(),
                    count: if ja { format!("{n}節") } else { format!("{n} sections") },
                    list: rows,
                }
            }));
            Markup::of(&Part {
                volume: Markup::each(volume),
                number: number.into(),
                title: title.into(),
                chapters,
            })
        }));
        Markup::of(&Cover {
            illustration: hermet::static_url!("img/hidamari.svg"),
            start: url(entries[0].url()),
            label: tr("Start reading", "最初から読む"),
            lead: description,
            line1: tr("Getting started with", "Rustではじめる"),
            line2: tr("web development in Rust", "Web開発入門"),
            contents,
            stats: tr("40 chapters · 13 appendices", "全40章・付録13編"),
            routes_label: tr("Choose a reading goal", "目的に合わせて読む"),
            route1_label: tr("Chapters 1–4", "第1〜4章"),
            route1_title: tr("Build your first site", "最初のサイトを作る"),
            route1_desc: tr("Run your site locally and learn how to prepare for deployment.", "手元でサイトを動かし、公開前の確認をします。"),
            route2_label: tr("Volume 2 · Chapters 14–28", "第2巻・第14〜28章"),
            route2_title: tr("Build a web app", "Webアプリを作る"),
            route2_desc: tr("Add forms, store data, and let members log in.", "フォームで入力を受け取り、データを保存し、会員がログインできるようにします。"),
            route3_label: tr("For experienced Rust web developers", "RustでのWeb開発経験がある方へ"),
            route3_title: tr("Understand how Hermet works", "Hermetの仕組みを知る"),
            route3_k: tr("Appendix K", "付録K"),
            route3_chapters: tr("Chapters 10–13", "第10〜13章"),
            route3_setup: tr("Exercise setup (Chapter 2)", "実習の準備（第2章）"),
            route3_guide: tr("Hermet Guide", "Hermet ガイド（英語）"),
            appendix_k: url(&format!("{home}appendices/k/")),
            chapter_10: url(&format!("{home}chapter-10/10-01/")),
            chapter_2: url(&format!("{home}chapter-02/02-01/")),
            toc,
        })
    } else {
        let key = folder(p.entry());
        let &(start, n) = folder_ranges(ja, entries).get(key).unwrap();
        let (chapter, name) = if let Some(num) = key.strip_prefix("chapter-") {
            let num = num.parse::<usize>().expect("numbered chapter directory");
            chapter_titles(ja)
                .get(num - 1)
                .copied()
                .expect("chapter in contents.md")
        } else {
            (tr("Appendices", "付録"), tr("Reference", "資料集"))
        };
        let (number, title) = section(p.entry(), ja);
        let turn = |e: Option<&MarkdownEntry>, rel, label| {
            Markup::each(e.into_iter().map(|e| Turn {
                url: url(e.url()),
                title: if e.url() == home {
                    contents.to_string()
                } else {
                    section(e, ja).1.into()
                },
                rel,
                label,
            }))
        };
        Markup::of(&Reading {
            chapter: chapter.into(),
            name: name.into(),
            title: title.into(),
            number: number.into(),
            #[cfg(not(target_arch = "wasm32"))]
            body: p.body_with_images(|path| FIGURES.get().expect("book prepared").image(path))
                .expect("valid book image dimensions and sources"),
            #[cfg(target_arch = "wasm32")]
            body: Markup::empty(),
            list: list(&entries[start..start + n]),
            home: url(&format!("{home}#contents")),
            contents,
            top: tr("Back to top", "ページ上部へ"),
            sidebar_label: tr("Chapter sidebar", "章のサイドバー"),
            sections_label: tr("Chapter sections", "この章の節一覧"),
            pager_label: tr("Previous and next sections", "前後の節"),
            prev: turn(p.previous(), "prev", tr("← Previous", "← 前へ")),
            next: turn(p.next(), "next", tr("Next →", "次へ →")),
        })
    };
    Book {
        title: p.title().into(),
        path: p.url().into(),
        description,
        og_type: if cover { "website" } else { "article" },
        og_locale: tr("en_US", "ja_JP"),
        og_image: tr("https://hermet.build/og-book-en.png", "https://hermet.build/og-book-ja.png"),
        og_alt: tr(
            "Getting started with web development in Rust, the Hermet Beginner’s Book. An illustration of Hidamari Books.",
            "Hermet入門書『RustではじめるWeb開発入門』と、ひだまり書店のイラスト。",
        ),
        home: url(&format!("{home}#contents")),
        contents,
        tools_label: tr("Book tools", "入門書ツール"),
        other: url(other),
        code: tr("ja", "en"),
        language: tr("日本語", "English"),
        skip: tr("Skip to content", "本文へ"),
        dark: hermet::static_url!("img/hermet-logo-dark.webp"),
        light: hermet::static_url!("img/hermet-logo-light.webp"),
        theme: Markup::of(&ThemeToggle {
            label: tr("Switch theme", "テーマを切り替える"),
        }),
        preload: FontPreload::markup(),
        main,
    }
}
// Adapt the print headings and reading order without changing the manuscripts.
#[cfg(not(target_arch = "wasm32"))]
pub fn prepare() -> std::io::Result<&'static figures::Figures> {
    use std::{fs, path::Path};
    let site = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stage = site.join(".hermet/book");
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;
    fs::write(stage.join("style.css"), concat!(include_str!("book.css"), "\n", include_str!("figures.css")))?;
    let mut figures = figures::Figures::default();
    let mut source_kinds = std::collections::HashMap::new();
    for lang in ["en", "ja"] {
        let root = site.join("../docs/beginners-book").join(lang);
        let out = stage.join(lang);
        fs::create_dir_all(&out)?;
        let toc = fs::read_to_string(root.join("contents.md"))?;
        let title = toc.lines().next().unwrap().trim_start_matches("# ");
        fs::write(out.join("index.md"), manuscript(title, 0, ""))?;
        for (i, line) in toc.lines().filter(|l| l.starts_with("- [")).enumerate() {
            let name = line.split_once("](").unwrap().1.split(')').next().unwrap();
            assert!(name.ends_with(".md") && !name.contains("..") && !name.starts_with('/'));
            let text = fs::read_to_string(root.join(name))?;
            let (heading, body) = text.split_once('\n').unwrap();
            // Appendix A opens with an introduction to the whole set.
            // Use the contents entry for the page title and retain that introduction.
            let heading = if name == "appendices/a.md" {
                line[3..].split_once("](").unwrap().0
            } else {
                heading
            };
            let title = heading.trim_start_matches('#').trim().replace('`', "");
            let title = title.replace('　', " ");
            let body = rewrite_body(body, Some((&mut figures, lang)), &mut source_kinds).map_err(|err| {
                std::io::Error::new(err.kind(), format!("docs/beginners-book/{lang}/{name}: {err}"))
            })?;
            let path = out.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, manuscript(&title, i + 1, &body))?;
        }
    }
    FIGURES.set(figures).map_err(|_| std::io::Error::other("book prepared twice"))?;
    Ok(FIGURES.get().expect("book prepared"))
}

#[cfg(not(target_arch = "wasm32"))]
fn manuscript(title: &str, order: usize, body: &str) -> String {
    let title = toml::Value::String(title.into());
    format!("+++\ntitle = {title}\norder = {order}\n+++\n{body}")
}

// The 0.12 site can publish a preview before the book's release tag exists.
// Pin that preview to the reviewed sources on main. Later releases of the
// website must keep linking to the version used by the book.
#[cfg(not(target_arch = "wasm32"))]
fn book_source_ref(site_version: &str) -> &'static str {
    if site_version.starts_with("0.12.") {
        "82b4394580755cfeab1a8d6c4958af5a321e04d4"
    } else {
        "v0.14.0"
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn rewrite_body(
    body: &str,
    mut figures: Option<(&mut figures::Figures, &str)>,
    source_kinds: &mut std::collections::HashMap<String, &'static str>,
) -> std::io::Result<String> {
    use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};

    // Promote print headings by one level. In headings, <h1> and Vec<Book>
    // are literal text. Keep the manuscript's relative source links usable on
    // GitHub, but send readers of the website to the book's version of Hermet.
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0;
    let mut heading = false;
    for (event, range) in Parser::new(body).into_offset_iter() {
        if !heading && range.start < cursor {
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
                if !heading && info.as_ref() == "text" =>
            {
                if let Some((ref mut figures, lang)) = figures {
                    figures.replace_figure(body, range, lang, &mut out, &mut cursor)?;
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) if !heading => {
                let path = match (dest_url.strip_prefix("../../../../"), dest_url.strip_prefix("../../practice/")) {
                    (Some(path), _) if path.starts_with("examples/") => path.to_string(),
                    (_, Some(path)) => format!("docs/beginners-book/practice/{path}"),
                    _ => continue,
                };
                // Only rewrite inline links of the form [label](path).
                let Some(label) = body[range.clone()].strip_suffix(&format!("({dest_url})")) else {
                    continue;
                };
                let kind = if let Some(&kind) = source_kinds.get(&path) {
                    kind
                } else {
                    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(&path);
                    let metadata = source.metadata().map_err(|err| {
                        std::io::Error::new(err.kind(), format!("cannot resolve source link to {path}: {err}"))
                    })?;
                    let kind = if metadata.is_dir() { "tree" } else { "blob" };
                    source_kinds.insert(path.clone(), kind);
                    kind
                };
                out.push_str(&body[cursor..range.start]);
                out.push_str(label);
                let revision = book_source_ref(env!("CARGO_PKG_VERSION"));
                out.push_str(&format!("(https://github.com/toshi-kuji/hermet/{kind}/{revision}/{path})"));
                cursor = range.end;
            }
            Event::Start(Tag::Heading {
                level: HeadingLevel::H3 | HeadingLevel::H4,
                ..
            }) => {
                out.push_str(&body[cursor..range.start]);
                cursor = range.start + 1; // drop the first '#'
                heading = true;
            }
            Event::Code(_) if heading => {
                out.push_str(&body[cursor..range.start].replace('<', "&lt;"));
                cursor = range.end;
                out.push_str(&body[range]);
            }
            Event::End(TagEnd::Heading(_)) if heading => {
                out.push_str(&body[cursor..range.end].replace('<', "&lt;"));
                cursor = range.end;
                heading = false;
            }
            _ => {}
        }
    }
    out.push_str(&body[cursor..]);
    Ok(out)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn adapt_body(body: &str) -> std::io::Result<String> {
    rewrite_body(body, None, &mut std::collections::HashMap::new())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_longer_closing_fence_ends_the_example() {
        for marker in ["```", "~~~"] {
            let example = format!("{marker}markdown\n### <inside>\n{marker}{marker}\n");
            assert_eq!(
                adapt_body(&format!("{example}### <outside>\n")).unwrap(),
                format!("{example}## &lt;outside>\n"),
            );
        }
    }

    #[test]
    fn heading_code_spans_keep_literal_angle_brackets() {
        assert_eq!(
            adapt_body("#### Vec<T> and ``a ` <T>`` and ``<U>`` and `<V>` then <W>\n").unwrap(),
            "### Vec&lt;T> and ``a ` <T>`` and ``<U>`` and `<V>` then &lt;W>\n",
        );
    }

    #[test]
    fn source_links_leave_code_examples_alone() {
        let link = "[login](../../../../examples/login)";
        let example = format!("`{link}`\n\n```md\n{link}\n```\n");
        assert_eq!(adapt_body(&example).unwrap(), example);
        let revision = book_source_ref(env!("CARGO_PKG_VERSION"));
        for folder in ["src", "manual"] {
            assert_eq!(
                adapt_body(&format!("[files](../../practice/{folder})")).unwrap(),
                format!("[files](https://github.com/toshi-kuji/hermet/tree/{revision}/docs/beginners-book/practice/{folder})"),
            );
        }
    }

    #[test]
    fn book_sources_stay_pinned_after_release() {
        assert_eq!(book_source_ref("0.12.0"), "82b4394580755cfeab1a8d6c4958af5a321e04d4");
        assert_eq!(book_source_ref("0.14.0"), "v0.14.0");
        assert_eq!(book_source_ref("0.15.0"), "v0.14.0");
    }

    #[test]
    fn missing_source_links_fail_even_with_a_prose_label() {
        let err = adapt_body("[the Markdown example](../../../../examples/markdown/no-such-page.rs)").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(err.to_string().contains("examples/markdown/no-such-page.rs"));
    }

    #[test]
    fn titles_round_trip_through_toml() {
        let title = "書店 \"Cafe\u{301}\" \\ Rust\u{200b}";
        let page = manuscript(title, 7, "Body");
        let front = page.strip_prefix("+++\n").unwrap().strip_suffix("+++\nBody").unwrap();
        let table: toml::Table = toml::from_str(front).unwrap();
        assert_eq!(table["title"].as_str(), Some(title));
        assert_eq!(table["order"].as_integer(), Some(7));
    }

    #[test]
    fn single_pass_rewrites_headings_links_and_figures_including_caption_links() {
        let revision = book_source_ref(env!("CARGO_PKG_VERSION"));
        let body = concat!(
            "### Vec<T> and `<U>`\n\n",
            "See [login](../../../../examples/login).\n\n",
            "```text\n",
            "A → [Send]\n",
            "```\n\n",
            "Figure 1-3  Flow in [src](../../practice/src) and [login](../../../../examples/login).\n\n",
            "#### Next <step>\n",
        );
        let mut figures = figures::Figures::default();
        let mut source_kinds = std::collections::HashMap::new();
        let out = rewrite_body(body, Some((&mut figures, "en")), &mut source_kinds).unwrap();
        let expected = format!(
            concat!(
                "## Vec&lt;T> and `<U>`\n\n",
                "See [login](https://github.com/toshi-kuji/hermet/tree/{rev}/examples/login).\n\n",
                "![A → \\[Send\\]](/figures/en-1-3.svg)\n\n",
                "**Figure 1-3** Flow in [src](https://github.com/toshi-kuji/hermet/tree/{rev}/docs/beginners-book/practice/src) ",
                "and [login](https://github.com/toshi-kuji/hermet/tree/{rev}/examples/login).\n\n",
                "### Next &lt;step>\n",
            ),
            rev = revision,
        );
        assert_eq!(out, expected);
        assert_eq!(source_kinds.len(), 2);
        assert_eq!(source_kinds.get("examples/login").copied(), Some("tree"));
        assert_eq!(source_kinds.get("docs/beginners-book/practice/src").copied(), Some("tree"));
    }

    #[test]
    fn cached_folder_ranges_and_chapter_titles_match_linear_scan() {
        for (ja, base) in [(false, "/book/"), (true, "/ja/book/")] {
            let toc = outline(ja);
            let urls: Vec<String> = toc
                .lines()
                .filter(|l| l.starts_with("- ["))
                .map(|line| {
                    let name = line.split_once("](").unwrap().1.split(')').next().unwrap();
                    let stem = name.strip_suffix(".md").unwrap();
                    format!("{base}{stem}/")
                })
                .collect();
            let ranges = index_folder_ranges(urls.iter().map(String::as_str));
            for url in &urls {
                let key = folder_of_url(url);
                let expected_start = urls.iter().position(|u| folder_of_url(u) == key).unwrap();
                let expected_len = urls[expected_start..]
                    .iter()
                    .take_while(|u| folder_of_url(u) == key)
                    .count();
                assert_eq!(ranges.get(key).copied(), Some((expected_start, expected_len)));
            }
            let expected_titles: Vec<(&str, &str)> = toc
                .lines()
                .filter_map(|s| s.strip_prefix("### "))
                .map(split)
                .collect();
            assert_eq!(chapter_titles(ja), expected_titles.as_slice());
            assert_eq!(expected_titles.len(), 40);
            assert!(ranges.contains_key("appendices"));
        }
    }
}
