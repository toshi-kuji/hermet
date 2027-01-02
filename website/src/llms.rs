//! The two files for AI agents: `llms.txt`, the index of the guide with one line per chapter, and `llms-full.txt`, the
//! whole guide as one Markdown file. The render program writes them beside the generated pages (`src/bin/render.rs`).
//!
//! A chapter's text is its HTML template, so the Markdown is converted from the HTML the page shows. The conversion
//! knows the tags the chapters use and stops at any other tag or attribute: a chapter that starts using a new one
//! fails the build instead of losing text here.

/// The site's address: links between chapters are written in full, since the file is read away from the site.
pub const ORIGIN: &str = "https://hermet.build";

/// One chapter to include: the heading of its page, its path (`/guide/pages`) and its body as HTML.
#[allow(dead_code)]
pub struct Section {
    pub title: &'static str,
    pub path: String,
    pub html: String,
}

/// One chapter to include from already-parsed DOM nodes.
pub struct NodeSection<'a> {
    pub title: &'static str,
    pub path: String,
    pub nodes: &'a [Node],
}

/// `llms-full.txt`: `intro` (the heading and the summary of `llms.txt`), then each chapter under a `##` heading with
/// its URL. The chapters' own headings go one level lower than on the page (`<h2>` is `###`).
#[allow(dead_code)]
pub fn full(intro: &str, sections: &[Section]) -> Result<String, String> {
    let parsed: Vec<Vec<Node>> = sections
        .iter()
        .map(|section| parse(&section.html).map_err(|why| format!("{}: {why}", section.path)))
        .collect::<Result<_, _>>()?;
    let node_sections: Vec<NodeSection<'_>> = sections
        .iter()
        .zip(&parsed)
        .map(|(section, nodes)| NodeSection {
            title: section.title,
            path: section.path.clone(),
            nodes,
        })
        .collect();
    full_from_nodes(intro, &node_sections)
}

/// `llms-full.txt` from pre-parsed chapter DOM nodes.
pub fn full_from_nodes(intro: &str, sections: &[NodeSection<'_>]) -> Result<String, String> {
    let mut out = format!("{}\n\nThis file is the whole getting-started guide in one file. Each chapter is also a web page at the URL under its heading.\n", intro.trim_end());
    for section in sections {
        let body = markdown_from_nodes(section.nodes, &section.path)
            .map_err(|why| format!("{}: {why}", section.path))?;
        out.push_str(&format!(
            "\n## {}\n\nSource: <{ORIGIN}{}>\n\n{body}\n",
            text(section.title),
            section.path
        ));
    }
    Ok(out)
}

/// The line of the manuscript (`src/llms_index.md`) where the list of chapters goes.
const CHAPTERS_HERE: &str = "<!-- chapters -->\n";

/// The manuscript's text before and after the list of chapters.
fn around(manuscript: &str) -> Result<(&str, &str), String> {
    match manuscript.split_once(CHAPTERS_HERE) {
        Some((before, after)) if !after.contains(CHAPTERS_HERE) => Ok((before, after)),
        _ => Err("src/llms_index.md: the line <!-- chapters --> must be there once".to_string()),
    }
}

/// The part of the manuscript before the chapters: the heading, the summary and the note on who the guide is for.
pub fn intro(manuscript: &str) -> Result<&str, String> {
    Ok(around(manuscript)?.0)
}

/// One chapter in `llms.txt`: its name in the contents, its path (`/guide/pages`) and what it tells, in one line of Markdown.
pub struct Entry {
    pub name: &'static str,
    pub path: String,
    pub summary: &'static str,
}

/// `llms.txt`: the manuscript with the chapters where it says, each group under a `##` heading with one entry per
/// chapter. An entry is a Markdown link and what it tells, `- [name](URL): what it tells`: the form the llms.txt
/// proposal gives for a list of files, and the one a program that reads the file looks for.
pub fn index(manuscript: &str, groups: &[(&str, Vec<Entry>)]) -> Result<String, String> {
    let (before, after) = around(manuscript)?;
    entries_only(before)?;
    entries_only(after)?;
    let mut out = before.to_string();
    for (name, entries) in groups {
        out.push_str(&format!("## {}\n\n", text(name)));
        for entry in entries {
            if entry.summary.contains('\n') {
                return Err(format!("{}: the summary is more than one line", entry.path));
            }
            out.push_str(&format!(
                "- [{}]({ORIGIN}{}): {}\n",
                text(entry.name),
                entry.path,
                entry.summary
            ));
        }
        out.push('\n');
    }
    out.push_str(after.trim_start_matches('\n'));
    Ok(out)
}

/// The links of the manuscript are entries of a list, `- [name](URL): what it tells`, and are written to `llms.txt` as
/// they are. A link anywhere else, or an entry whose URL holds whitespace, stops the build.
fn entries_only(manuscript: &str) -> Result<(), String> {
    for line in manuscript.lines() {
        let entry = line
            .strip_prefix("- [")
            .and_then(|rest| rest.split_once("]("))
            .and_then(|(_, rest)| rest.split_once("): "));
        match entry {
            Some((url, _)) if !url.contains(char::is_whitespace) => {}
            _ if line.contains("](") => {
                return Err(format!(
                    "src/llms_index.md: a link that is not an entry of a list: {}",
                    line.trim_end()
                ))
            }
            _ => {}
        }
    }
    Ok(())
}

/// A chapter's HTML as Markdown. `path` is the chapter's own path, for links to a heading of the same chapter (`#id`).
#[allow(dead_code)]
pub fn markdown(html: &str, path: &str) -> Result<String, String> {
    let nodes = parse(html)?;
    markdown_from_nodes(&nodes, path)
}

/// A chapter's parsed DOM nodes as Markdown.
pub fn markdown_from_nodes(nodes: &[Node], path: &str) -> Result<String, String> {
    Ok(blocks(nodes, path)?.join("\n\n"))
}

/// Reuse the chapter parser for the static page outline. Keep inline code as plain text.
#[allow(dead_code)]
pub fn headings(html: &str) -> Result<Vec<(&'static str, String, String)>, String> {
    let nodes = parse(html)?;
    headings_from_nodes(&nodes)
}

/// Collect top-level `h2` and `h3` headings from parsed chapter DOM nodes. Keep inline code as plain text.
pub fn headings_from_nodes(nodes: &[Node]) -> Result<Vec<(&'static str, String, String)>, String> {
    let mut headings = Vec::new();
    for node in nodes {
        let Node::Element {
            tag,
            attrs,
            children,
        } = node
        else {
            continue;
        };
        let level = match tag.as_str() {
            "h2" => "2",
            "h3" => "3",
            _ => continue,
        };
        let mut title = String::new();
        plain(children, &mut title)?;
        headings.push((
            level,
            attr(attrs, "id").unwrap_or_default().to_owned(),
            title,
        ));
    }
    Ok(headings)
}

/// A chapter's HTML, read. The Japanese version of a chapter is made from it too (`components::guide::translation`).
pub enum Node {
    Text(String),
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
        children: Vec<Node>,
    },
}

/// The tags of the chapters, each with the attributes it may carry. An attribute's value is not restricted here; the
/// ones that change the output (`class` of `<div>`, `data-lang`, `href`) are read where they are used.
const TAGS: [(&str, &[&str]); 20] = [
    ("p", &["id"]),
    ("h2", &["id"]),
    ("h3", &["id"]),
    ("ul", &[]),
    ("ol", &["class"]),
    ("li", &[]),
    ("table", &[]),
    ("thead", &[]),
    ("tbody", &[]),
    ("tr", &[]),
    ("th", &["scope"]),
    ("td", &["data-label"]),
    (
        "div",
        &["class", "id", "data-kind", "role", "tabindex", "aria-label"],
    ),
    ("x-code", &["class", "data-file"]),
    ("pre", &["class", "data-lang"]),
    ("code", &["class"]),
    ("span", &["class", "lang"]),
    ("a", &["href", "lang", "hreflang"]),
    ("strong", &[]),
    ("b", &[]),
];

#[cfg(test)]
thread_local! {
    static PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn parse_calls() -> usize {
    PARSE_CALLS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub fn reset_parse_calls() {
    PARSE_CALLS.with(|count| count.set(0));
}

pub fn parse(html: &str) -> Result<Vec<Node>, String> {
    #[cfg(test)]
    PARSE_CALLS.with(|count| count.set(count.get() + 1));
    // The open elements (name, attributes, children so far), innermost last; the first entry holds the top level
    type Open = (String, Vec<(String, String)>, Vec<Node>);
    let mut open: Vec<Open> = vec![(String::new(), Vec::new(), Vec::new())];
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->").ok_or("a comment is not closed")?;
            rest = &after[end + 3..];
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').ok_or("a closing tag is not closed")?;
            let tag = &after[..end];
            let (name, attrs, children) = open.pop().expect("the top level is always there");
            if name != tag || open.is_empty() {
                return Err(format!("</{tag}> closes <{name}>"));
            }
            open.last_mut()
                .expect("checked above")
                .2
                .push(Node::Element {
                    tag: name,
                    attrs,
                    children,
                });
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix('<') {
            let end = after.find('>').ok_or("a tag is not closed")?;
            let (tag, attrs) = start_tag(&after[..end])?;
            open.push((tag, attrs, Vec::new()));
            rest = &after[end + 1..];
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            open.last_mut()
                .expect("the top level is always there")
                .2
                .push(Node::Text(decode(&rest[..end])?));
            rest = &rest[end..];
        }
    }
    let (name, _, nodes) = open.pop().expect("the top level is always there");
    if !open.is_empty() {
        return Err(format!("<{name}> is not closed"));
    }
    Ok(nodes)
}

/// `p`, `td data-label="Meaning"`, `x-code class="doc-code" data-file`: the name and the attributes.
fn start_tag(inside: &str) -> Result<(String, Vec<(String, String)>), String> {
    let (tag, mut rest) = inside
        .split_once(char::is_whitespace)
        .unwrap_or((inside, ""));
    let Some((_, allowed)) = TAGS.iter().find(|(name, _)| *name == tag) else {
        return Err(format!(
            "<{tag}> is not a tag the conversion to Markdown knows (src/llms.rs)"
        ));
    };
    let mut attrs = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let name = &rest[..end];
        rest = &rest[end..];
        let value = match rest.strip_prefix("=\"") {
            Some(after) => {
                let close = after
                    .find('"')
                    .ok_or_else(|| format!("<{tag}>: the value of {name} is not closed"))?;
                rest = &after[close + 1..];
                decode(&after[..close])?
            }
            None if rest.starts_with('=') => {
                return Err(format!(
                    "<{tag}>: the value of {name} is not in double quotes"
                ))
            }
            None => String::new(),
        };
        if !allowed.contains(&name) {
            return Err(format!(
                "<{tag} {name}> is not an attribute the conversion to Markdown knows (src/llms.rs)"
            ));
        }
        attrs.push((name.to_string(), value));
    }
    Ok((tag.to_string(), attrs))
}

/// The character references the templates and the highlighter write.
fn decode(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let end = after
            .find(';')
            .ok_or("a & that starts no character reference")?;
        out.push(match &after[..=end] {
            "&lt;" => '<',
            "&gt;" => '>',
            "&amp;" => '&',
            "&quot;" | "&#34;" => '"',
            "&#39;" => '\'',
            "&#123;" => '{',
            "&#125;" => '}',
            other => return Err(format!("{other} is not a character reference the conversion to Markdown knows (src/llms.rs)")),
        });
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, value)| value.as_str())
}

/// The blocks of a container (the chapter, a note, a list item), each as its Markdown without the blank lines around it.
fn blocks(nodes: &[Node], path: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    // Text and inline elements directly in the container, up to the next block: one paragraph
    let mut run: Vec<&Node> = Vec::new();
    for node in nodes {
        let Node::Element {
            tag,
            attrs,
            children,
        } = node
        else {
            run.push(node);
            continue;
        };
        if matches!(tag.as_str(), "code" | "a" | "strong" | "b") {
            run.push(node);
            continue;
        }
        flush(&mut run, &mut out, path)?;
        match tag.as_str() {
            "p" => out.push(paragraph(&inline(children, path)?)),
            "h2" => out.push(format!("### {}", inline(children, path)?)),
            "h3" => out.push(format!("#### {}", inline(children, path)?)),
            "ul" | "ol" => out.push(list(children, tag == "ol", path)?),
            "table" => out.push(table(children, path)?),
            "pre" => out.push(fence(attrs, children)?),
            // <x-code> adds the Copy button; its content is the name of the file (if any) and the sample
            "x-code" => out.extend(blocks(children, path)?),
            // The name of the file a sample belongs to, or what the sample is
            "span" if attr(attrs, "class") == Some("doc-file") => out.push(format!("{}:", inline(children, path)?)),
            "div" => match attr(attrs, "class") {
                // The wrapper that lets a wide table scroll
                Some("doc-table") => out.extend(blocks(children, path)?),
                Some("doc-note") => out.push(quote(&blocks(children, path)?.join("\n\n"))),
                other => return Err(format!("<div class={other:?}> is not a block the conversion to Markdown knows (src/llms.rs)")),
            },
            other => return Err(format!("<{other}> is not expected here")),
        }
    }
    flush(&mut run, &mut out, path)?;
    Ok(out)
}

fn flush(run: &mut Vec<&Node>, out: &mut Vec<String>, path: &str) -> Result<(), String> {
    let mut text = String::new();
    for node in run.drain(..) {
        inline_node(node, path, &mut text)?;
    }
    let text = collapse(&text);
    if !text.is_empty() {
        out.push(paragraph(&text));
    }
    Ok(())
}

/// A note (`<div class="doc-note">`) as a block quote.
fn quote(body: &str) -> String {
    body.lines()
        .map(|line| {
            if line.is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A paragraph whose first characters would start another kind of block in Markdown (`1. `, `- `, `# `, `> `) keeps
/// them as text.
fn paragraph(text: &str) -> String {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && matches!(text[digits..].chars().next(), Some('.' | ')')) {
        return format!("{}\\{}", &text[..digits], &text[digits..]);
    }
    if matches!(text.chars().next(), Some('#' | '>' | '-' | '+')) {
        return format!("\\{text}");
    }
    text.to_string()
}

/// A list. An item is one line, or several blocks; the lines after the first are indented under the item's text.
fn list(items: &[Node], ordered: bool, path: &str) -> Result<String, String> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Node::Text(text) if text.trim().is_empty() => {}
            Node::Element { tag, children, .. } if tag == "li" => {
                let marker = if ordered {
                    format!("{}. ", out.len() + 1)
                } else {
                    "- ".to_string()
                };
                let indent = " ".repeat(marker.len());
                let body = blocks(children, path)?.join("\n\n");
                let lines: Vec<String> = body
                    .lines()
                    .enumerate()
                    .map(|(n, line)| {
                        if n == 0 || line.is_empty() {
                            line.to_string()
                        } else {
                            format!("{indent}{line}")
                        }
                    })
                    .collect();
                out.push(format!("{marker}{}", lines.join("\n")));
            }
            _ => return Err("a list holds something that is not <li>".to_string()),
        }
    }
    Ok(out.join("\n"))
}

/// A table: the first row is the header (the chapters' tables all have `<thead>`).
fn table(nodes: &[Node], path: &str) -> Result<String, String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    collect_rows(nodes, path, &mut rows)?;
    let Some(head) = rows.first() else {
        return Err("a table has no row".to_string());
    };
    let width = head.len();
    if let Some(row) = rows.iter().find(|row| row.len() != width) {
        return Err(format!(
            "a table row has {} cells and the header has {width}: {}",
            row.len(),
            row.join(" / ")
        ));
    }
    let line = |cells: &[String]| format!("| {} |", cells.join(" | "));
    let mut out = vec![line(head), line(&vec!["---".to_string(); width])];
    out.extend(rows[1..].iter().map(|row| line(row)));
    Ok(out.join("\n"))
}

fn collect_rows(nodes: &[Node], path: &str, rows: &mut Vec<Vec<String>>) -> Result<(), String> {
    for node in nodes {
        match node {
            Node::Text(text) if text.trim().is_empty() => {}
            Node::Element { tag, children, .. } if tag == "thead" || tag == "tbody" => {
                collect_rows(children, path, rows)?
            }
            Node::Element { tag, children, .. } if tag == "tr" => {
                let mut cells = Vec::new();
                for cell in children {
                    match cell {
                        Node::Text(text) if text.trim().is_empty() => {}
                        // A | inside a cell would end the cell, also inside a code span
                        Node::Element { tag, children, .. } if tag == "th" || tag == "td" => {
                            cells.push(inline(children, path)?.replace('|', "\\|"))
                        }
                        _ => {
                            return Err(
                                "a table row holds something that is not <th> or <td>".to_string()
                            )
                        }
                    }
                }
                rows.push(cells);
            }
            _ => return Err("a table holds something that is not a row".to_string()),
        }
    }
    Ok(())
}

/// A code sample: the text of `<pre>` without the highlighter's `<span>`s, in a fence longer than any run of
/// backticks in the sample.
fn fence(attrs: &[(String, String)], children: &[Node]) -> Result<String, String> {
    let mut code = String::new();
    plain(children, &mut code)?;
    let code = code.trim_end_matches('\n');
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest.max(2) + 1);
    // "text" is the highlighter's name for a sample in no language: the fence names none then
    let lang = attr(attrs, "data-lang")
        .filter(|lang| *lang != "text")
        .unwrap_or("");
    Ok(format!("{ticks}{lang}\n{code}\n{ticks}"))
}

/// The text of a code sample or a code span, as written.
fn plain(nodes: &[Node], out: &mut String) -> Result<(), String> {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Element { tag, children, .. } if tag == "code" || tag == "span" => {
                plain(children, out)?
            }
            Node::Element { tag, .. } => return Err(format!("<{tag}> inside code")),
        }
    }
    Ok(())
}

/// Text with code spans, links and bold, on one line.
fn inline(nodes: &[Node], path: &str) -> Result<String, String> {
    let mut out = String::new();
    for node in nodes {
        inline_node(node, path, &mut out)?;
    }
    Ok(collapse(&out))
}

fn inline_node(node: &Node, path: &str, out: &mut String) -> Result<(), String> {
    match node {
        Node::Text(value) => out.push_str(&text(value)),
        Node::Element {
            tag,
            attrs,
            children,
        } => match tag.as_str() {
            "code" => {
                let mut code = String::new();
                plain(children, &mut code)?;
                out.push_str(&code_span(&code));
            }
            "strong" | "b" => out.push_str(&format!("**{}**", inline(children, path)?)),
            "a" => {
                let href = attr(attrs, "href").ok_or("<a> without href")?;
                let url = match href {
                    _ if href.starts_with('#') => format!("{ORIGIN}{path}{href}"),
                    _ if href.starts_with('/') => format!("{ORIGIN}{href}"),
                    _ if href.starts_with("https://") => href.to_string(),
                    _ => return Err(format!("<a href=\"{href}\">: neither a path of this site, a #heading, nor an https:// URL")),
                };
                // A Markdown link, as in `llms.txt`. The destination ends at `)`, so a URL that holds one of the
                // characters that would end or change it stops the build instead of being encoded here
                if url.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>')) {
                    return Err(format!("<a href=\"{href}\">: a URL with whitespace, ( ) or < > cannot be written as a Markdown link"));
                }
                out.push_str(&format!("[{}]({url})", inline(children, path)?));
            }
            other => return Err(format!("<{other}> inside a line of text")),
        },
    }
    Ok(())
}

/// A code span. The delimiter is longer than any run of backticks in the code, and a space keeps a backtick at
/// either end apart from it.
fn code_span(code: &str) -> String {
    let code = collapse(code);
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    let pad = if code.starts_with('`') || code.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{code}{pad}{ticks}")
}

/// Text outside code: the characters Markdown reads as markup are kept as text.
fn text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Line breaks and runs of spaces in the HTML source are one space, as the browser shows them.
fn collapse(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(html: &str) -> String {
        markdown(html, "/guide/x").unwrap()
    }

    #[test]
    fn paragraphs_headings_and_inline_markup() {
        assert_eq!(
            md(r#"<p id="security">A paragraph with a bookmark.</p>"#),
            "A paragraph with a bookmark."
        );
        assert_eq!(md("<!-- note -->\n<p>Run <code>hermet check</code>, then\n  <strong>read</strong> it.</p><h2 id=\"a\">1. Build</h2><h3>More</h3>"), "Run `hermet check`, then **read** it.\n\n### 1. Build\n\n#### More");
        // Markdown's own characters in text stay text; in code they are written as they are
        assert_eq!(
            md("<p>a*b_c [d] &lt;e&gt; <code>&lt;x-a&gt; *b*</code></p>"),
            "a\\*b\\_c \\[d\\] \\<e> `<x-a> *b*`"
        );
        assert_eq!(
            md("<p><code>a `b` c</code> and <code>`</code></p>"),
            "``a `b` c`` and `` ` ``"
        );
        // A paragraph that would start a list or a heading
        assert_eq!(
            md("<p>1. first</p><p># not a heading</p>"),
            "1\\. first\n\n\\# not a heading"
        );
    }

    #[test]
    fn links_are_written_in_full() {
        assert_eq!(md("<p><a href=\"/guide/deploy#api-token\">Deploying</a>, <a href=\"#rules\">rules</a>, <a href=\"https://example.com/a?b=1&amp;c=2\">there</a>.</p>"), "[Deploying](https://hermet.build/guide/deploy#api-token), [rules](https://hermet.build/guide/x#rules), [there](https://example.com/a?b=1&c=2).");
        for href in [
            "https://example.com/&lt;path&gt;",
            "https://example.com/a(b)",
            "https://example.com/a b",
        ] {
            assert!(
                markdown(&format!("<p><a href=\"{href}\">a</a></p>"), "/guide/x").is_err(),
                "{href}"
            );
        }
        assert!(markdown("<p><a href=\"javascript:x\">a</a></p>", "/guide/x").is_err());
    }

    #[test]
    fn code_samples_lose_the_highlighting_and_keep_the_text() {
        let html = "<x-code class=\"doc-code\" data-file><span class=\"doc-file\">src/a.rs</span><pre class=\"highlight\" data-lang=\"rust\"><code class=\"language-rust\"><span class=\"k\">let</span> <span class=\"n\">a</span> = <span class=\"s\">&#34;&lt;b&gt; &amp; &#123;c}&#34;</span>;\n\n    <span class=\"c1\">// *kept*\n</span></code></pre></x-code>";
        assert_eq!(
            md(html),
            "src/a.rs:\n\n```rust\nlet a = \"<b> & {c}\";\n\n    // *kept*\n```"
        );
        // No language, and a sample that holds a fence itself
        assert_eq!(md("<pre>a\n```\nb</pre>"), "````\na\n```\nb\n````");
        assert_eq!(
            md("<pre class=\"highlight\" data-lang=\"text\"><code>plain</code></pre>"),
            "```\nplain\n```"
        );
    }

    #[test]
    fn lists_tables_and_notes() {
        assert_eq!(md("<ul>\n<li>One <code>a</code></li>\n<li><p>Two</p><p>More</p></li>\n</ul><ol class=\"doc-steps\"><li>First</li><li>Second</li></ol>"), "- One `a`\n- Two\n\n  More\n\n1. First\n2. Second");
        assert_eq!(md("<div class=\"doc-table\" role=\"region\" tabindex=\"0\" aria-label=\"Items and status\"><table>\n<thead>\n<tr>\n<th scope=\"col\">Item</th>\n<th scope=\"col\">Status</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>A</td>\n<td data-label=\"Status\"><code>a | b</code></td>\n</tr>\n</tbody>\n</table></div>"), "| Item | Status |\n| --- | --- |\n| A | `a \\| b` |");
        assert_eq!(md("<div class=\"doc-note\" data-kind=\"warn\"><b>Careful</b><p>One</p><ul><li>Two</li></ul></div>"), "> **Careful**\n>\n> One\n>\n> - Two");
    }

    #[test]
    fn what_the_conversion_does_not_know_stops_it() {
        for html in [
            "<p>a<br>b</p>",
            "<section>a</section>",
            "<p class=\"x\">a</p>",
            "<p>a &nbsp; b</p>",
            "<p>a</li>",
            "<p>a",
            "<div class=\"other\">a</div>",
            "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>",
        ] {
            assert!(markdown(html, "/guide/x").is_err(), "{html}");
        }
    }

    #[test]
    fn the_index_and_the_full_file_share_the_manuscript() {
        let manuscript = "# Site\n\n> Summary.\n\nNote.\n\n<!-- chapters -->\n\n## Reference\n\n- [R](https://example.com/r): r\n";
        let groups = [
            (
                "First [group]",
                vec![Entry {
                    name: "A",
                    path: "/guide/a".to_string(),
                    summary: "What `a` is.",
                }],
            ),
            (
                "Second",
                vec![Entry {
                    name: "B",
                    path: "/guide/b".to_string(),
                    summary: "B.",
                }],
            ),
        ];
        assert_eq!(
            index(manuscript, &groups).unwrap(),
            "# Site\n\n> Summary.\n\nNote.\n\n## First \\[group\\]\n\n- [A](https://hermet.build/guide/a): What `a` is.\n\n## Second\n\n- [B](https://hermet.build/guide/b): B.\n\n## Reference\n\n- [R](https://example.com/r): r\n"
        );
        // A link in the manuscript that is not an entry stops the build
        assert!(index(
            "# Site\n\nSee [x](https://example.com/x).\n\n<!-- chapters -->\n",
            &groups
        )
        .is_err());
        // The place of the chapters: once, on a line of its own
        for broken in ["# Site\n", "<!-- chapters -->\na\n<!-- chapters -->\n"] {
            assert!(
                index(broken, &groups).is_err() && intro(broken).is_err(),
                "{broken}"
            );
        }
        let intro = intro(manuscript).unwrap();
        let sections = [Section {
            title: "First [one]",
            path: "/guide/a".to_string(),
            html: "<p>Text.</p>".to_string(),
        }];
        assert_eq!(
            full(intro, &sections).unwrap(),
            "# Site\n\n> Summary.\n\nNote.\n\nThis file is the whole getting-started guide in one file. Each chapter is also a web page at the URL under its heading.\n\n## First \\[one\\]\n\nSource: <https://hermet.build/guide/a>\n\nText.\n"
        );
        let broken = [Section {
            title: "B",
            path: "/guide/b".to_string(),
            html: "<br>".to_string(),
        }];
        assert!(full(intro, &broken)
            .unwrap_err()
            .starts_with("/guide/b: <br>"));
    }
}
