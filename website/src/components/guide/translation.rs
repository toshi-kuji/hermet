//! The Japanese version of a chapter of the guide, made at static generation. A chapter is one HTML file, in English
//! (`chapters/about.html`), and its Japanese is a file of words (`chapters/ja/about.txt`): each text of the chapter in
//! English, and the Japanese under it. The page is the chapter's HTML with the texts replaced, so its headings' ids, its
//! tables and its code are there once.
//!
//! A file of words has two lines for each text, and an empty line between two texts. A text is written with the marks of
//! `components::text`: `code`, `**strong**`, `[a link](/path)`, and also `__the title of a note__`. The first three texts
//! are always the chapter's name in the contents, its title and its summary (`CHAPTERS` in `pages/guide.rs`): the same
//! English can have another Japanese in each of them, and in the text. A text that comes twice in the text is there once. A text with no words outside its code (`` `Shared` ``) is not there: it is the same
//! in both languages. In a code sample, each line of a comment is a text without marks (`// save the text`), and the code
//! is the same in both languages. In a diagram (`<x-code class="doc-code doc-diagram">`) each label is a text without
//! marks, and the lines, the arrows and the paths are the same.
//!
//! An English text without its Japanese stops the build, and so does a text the chapter no longer has. A change to the
//! English is therefore a change to the Japanese too.

use std::collections::BTreeSet;

use hermet::Markup;

use crate::components::text;
use crate::llms::{attr, parse, Node};
use crate::manifest::Lang;

/// The words of a chapter, read from its file.
pub struct Words {
    /// The name in the contents, the title and the summary
    names: [(&'static str, &'static str); 3],
    pairs: Vec<(&'static str, &'static str)>,
}

impl Words {
    pub fn read(file: &'static str) -> Result<Self, String> {
        let mut entries = Vec::new();
        for entry in file.trim().split("\n\n") {
            entries.push(
                entry
                    .split_once('\n')
                    .filter(|(_, japanese)| !japanese.is_empty() && !japanese.contains('\n'))
                    .ok_or_else(|| {
                        format!(
                            "not a text in English and its Japanese, on one line each:\n{entry}"
                        )
                    })?,
            );
        }
        if entries.len() < 3 {
            return Err("the chapter's name, title and summary come first".to_string());
        }
        let pairs = entries.split_off(3);
        if let Some((_, (english, _))) = pairs
            .iter()
            .enumerate()
            .find(|(at, (english, _))| pairs[..*at].iter().any(|(other, _)| other == english))
        {
            return Err(format!("twice: {english}"));
        }
        Ok(Self {
            names: [entries[0], entries[1], entries[2]],
            pairs,
        })
    }

    /// The Japanese of the chapter's name in the contents, its title and its summary, which `english` has in this order.
    pub fn names(&self, english: [&str; 3]) -> Result<[&'static str; 3], String> {
        match self.names.iter().zip(english).find(|((other, _), english)| other != english) {
            Some((_, english)) => Err(format!("the first three texts are the name, the title and the summary, and this one is not there:\n{english}")),
            None => Ok(self.names.map(|(_, japanese)| japanese)),
        }
    }

    /// The chapter in Japanese, along with its top-level `h2` and `h3` headings for the page outline.
    pub fn fill_nodes(
        &self,
        nodes: &[Node],
    ) -> Result<(Markup, Vec<(&'static str, String, String)>), String> {
        let mut fill = Fill {
            words: self,
            used: BTreeSet::new(),
            missing: Vec::new(),
            headings: Vec::new(),
        };
        let page = fill.blocks(nodes, true)?;
        if !fill.missing.is_empty() {
            return Err(format!(
                "no Japanese for these texts of the chapter:\n{}",
                fill.missing.join("\n")
            ));
        }
        let unused: Vec<&str> = self
            .pairs
            .iter()
            .map(|(english, _)| *english)
            .filter(|english| !fill.used.contains(*english))
            .collect();
        if !unused.is_empty() {
            return Err(format!(
                "the chapter no longer has these texts:\n{}",
                unused.join("\n")
            ));
        }
        Ok((page, fill.headings))
    }

    /// The chapter in Japanese. `html` is the chapter in English.
    #[allow(dead_code)]
    pub fn fill(&self, html: &str) -> Result<Markup, String> {
        let nodes = parse(html)?;
        let (page, _) = self.fill_nodes(&nodes)?;
        Ok(page)
    }
}

struct Fill<'a> {
    words: &'a Words,
    used: BTreeSet<String>,
    missing: Vec<String>,
    headings: Vec<(&'static str, String, String)>,
}

impl Fill<'_> {
    /// The Japanese of an English text, both with marks.
    fn japanese(&mut self, english: String) -> String {
        if let Some((_, japanese)) = self.words.pairs.iter().find(|(other, _)| *other == english) {
            self.used.insert(english);
            return japanese.to_string();
        }
        if !self.missing.contains(&english) {
            self.missing.push(english.clone());
        }
        english
    }

    /// The translated text of a line (with marks), or `None` if empty.
    fn line_text(&mut self, nodes: &[&Node]) -> Result<Option<String>, String> {
        let mut english = String::new();
        let mut words = false;
        for node in nodes {
            words |= marks(node, &mut english)?;
        }
        let english = english.split_whitespace().collect::<Vec<_>>().join(" ");
        if english.is_empty() {
            return Ok(None);
        }
        Ok(Some(if words {
            self.japanese(english)
        } else {
            english
        }))
    }

    /// The content of an element that holds a line of text.
    fn line(&mut self, nodes: &[Node]) -> Result<Markup, String> {
        self.run(&nodes.iter().collect::<Vec<_>>())
    }

    fn run(&mut self, nodes: &[&Node]) -> Result<Markup, String> {
        let Some(text) = self.line_text(nodes)? else {
            return Ok(Markup::empty());
        };
        Ok(render_line(&text))
    }

    fn heading(
        &mut self,
        level: &'static str,
        id: Option<&str>,
        children: &[Node],
        top_level: bool,
    ) -> Result<Markup, String> {
        let refs: Vec<&Node> = children.iter().collect();
        let Some(text) = self.line_text(&refs)? else {
            if top_level {
                self.headings
                    .push((level, id.unwrap_or_default().to_owned(), String::new()));
            }
            return Ok(Markup::empty());
        };
        let markup = render_line(&text);
        if top_level {
            if text
                .strip_prefix("__")
                .and_then(|text| text.split_once("__"))
                .is_some()
            {
                return Err("<b> inside code".to_string());
            }
            let title = text::plain(&text)?;
            self.headings
                .push((level, id.unwrap_or_default().to_owned(), title));
        }
        Ok(markup)
    }

    /// A text in an attribute, which has no marks.
    fn label(&mut self, attrs: &[(String, String)], name: &str) -> Result<String, String> {
        let english = attr(attrs, name).ok_or_else(|| format!("no {name}"))?;
        Ok(if english.contains(char::is_alphabetic) {
            self.japanese(english.to_string())
        } else {
            english.to_string()
        })
    }

    /// Elements with text between them (the chapter, a list, a table, an item, a note).
    fn blocks(&mut self, nodes: &[Node], top_level: bool) -> Result<Markup, String> {
        let mut out = Vec::new();
        let mut run: Vec<&Node> = Vec::new();
        for node in nodes {
            match node {
                Node::Element {
                    tag,
                    attrs,
                    children,
                } if !matches!(tag.as_str(), "code" | "a" | "strong" | "b") => {
                    out.push(self.run(&std::mem::take(&mut run))?);
                    out.push(self.block(tag, attrs, children, top_level)?);
                }
                _ => run.push(node),
            }
        }
        out.push(self.run(&run)?);
        Ok(Markup::each(out))
    }

    fn block(
        &mut self,
        tag: &str,
        attrs: &[(String, String)],
        children: &[Node],
        top_level: bool,
    ) -> Result<Markup, String> {
        let id = attr(attrs, "id").map(str::to_string);
        let class = attr(attrs, "class");
        Ok(match (tag, id, class) {
            ("p", None, _) => Markup::of(&Paragraph { text: self.line(children)? }),
            ("p", Some(id), _) => Markup::of(&ParagraphId { id, text: self.line(children)? }),
            ("h2", id, _) => {
                let text = self.heading("2", id.as_deref(), children, top_level)?;
                match id {
                    None => Markup::of(&Heading2 { text }),
                    Some(id) => Markup::of(&Heading2Id { id, text }),
                }
            }
            ("h3", Some(id), _) => {
                let text = self.heading("3", Some(&id), children, top_level)?;
                Markup::of(&Heading3 { id, text })
            }
            ("ul", ..) => Markup::of(&List { text: self.blocks(children, false)? }),
            ("ol", _, None) => Markup::of(&Numbered { text: self.blocks(children, false)? }),
            ("ol", _, Some("doc-steps")) => Markup::of(&Steps { text: self.blocks(children, false)? }),
            ("li", ..) => Markup::of(&Item { text: self.blocks(children, false)? }),
            ("div", _, Some("doc-table")) => match children {
                [Node::Element { tag, children, .. }] if tag == "table" => Markup::of(&Table { label: self.label(attrs, "aria-label")?, text: self.blocks(children, false)? }),
                _ => return Err("a doc-table that holds something besides one table".to_string()),
            },
            ("thead", ..) => Markup::of(&TableHead { text: self.blocks(children, false)? }),
            ("tbody", ..) => Markup::of(&TableBody { text: self.blocks(children, false)? }),
            ("tr", ..) => Markup::of(&Row { text: self.blocks(children, false)? }),
            ("th", ..) => Markup::of(&HeaderCell { text: self.line(children)? }),
            ("td", ..) => Markup::of(&Cell { label: self.label(attrs, "data-label")?, text: self.line(children)? }),
            ("div", id, Some("doc-note")) => {
                let text = self.blocks(children, false)?;
                match (id, attr(attrs, "data-kind")) {
                    (None, None) => Markup::of(&Note { text }),
                    (Some(id), None) => Markup::of(&NoteId { id, text }),
                    (None, Some(kind)) => Markup::of(&NoteKind { kind: kind.to_string(), text }),
                    _ => return Err("a note with an id and a kind".to_string()),
                }
            }
            ("x-code", _, Some(class)) => match children {
                [Node::Element { tag, children, .. }, pre] if tag == "span" => {
                    // The path of a file is the same in both languages; other words (`src/lib.rs (excerpt)`) are not
                    let file = match children.as_slice() {
                        [Node::Text(path)] if !path.contains(' ') => Markup::of(&AsIs { text: path.clone() }),
                        _ => self.line(children)?,
                    };
                    Markup::of(&SampleFile { class: class.to_string(), file, text: self.code(class, pre)? })
                }
                [pre] => Markup::of(&Sample { class: class.to_string(), text: self.code(class, pre)? }),
                _ => return Err("an x-code that holds something besides the name of a file and a code sample".to_string()),
            },
            ("pre", None, None) => Markup::of(&CodePlain { text: self.tokens(children)? }),
            _ => return Err(format!("<{tag}> with these attributes is not known here (src/components/guide/translation.rs)")),
        })
    }

    /// The code sample of an `<x-code>`. Only its comments are in Japanese, and the labels of a diagram.
    fn code(&mut self, class: &str, pre: &Node) -> Result<Markup, String> {
        let Node::Element {
            tag,
            attrs,
            children,
        } = pre
        else {
            return Err("text beside a code sample".to_string());
        };
        if class.split(' ').any(|class| class == "doc-diagram") {
            return match (attr(attrs, "data-lang"), children.as_slice()) {
                (
                    lang,
                    [Node::Element {
                        attrs, children, ..
                    }],
                ) => {
                    let [Node::Text(text)] = children.as_slice() else {
                        return Err("a diagram that is not plain text".to_string());
                    };
                    let text = Markup::of(&AsIs {
                        text: self.diagram(text),
                    });
                    Ok(match lang {
                        Some(lang) => Markup::of(&Code {
                            lang: lang.to_string(),
                            class: attr(attrs, "class").unwrap_or_default().to_string(),
                            text,
                        }),
                        None => Markup::of(&CodePlain { text }),
                    })
                }
                _ => Err("not a diagram".to_string()),
            };
        }
        match (tag.as_str(), attr(attrs, "data-lang"), children.as_slice()) {
            (
                "pre",
                Some(lang),
                [Node::Element {
                    tag,
                    attrs,
                    children,
                }],
            ) if tag == "code" => Ok(Markup::of(&Code {
                lang: lang.to_string(),
                class: attr(attrs, "class").unwrap_or_default().to_string(),
                text: self.tokens(children)?,
            })),
            ("pre", None, [Node::Element { tag, children, .. }]) if tag == "code" => {
                Ok(Markup::of(&CodePlain {
                    text: self.tokens(children)?,
                }))
            }
            _ => Err("not a code sample".to_string()),
        }
    }

    /// The content of a code sample: text and the highlighter's `<span>`s.
    fn tokens(&mut self, nodes: &[Node]) -> Result<Markup, String> {
        let parts: Result<Vec<Markup>, String> = nodes
            .iter()
            .map(|node| match node {
                Node::Text(text) => Ok(Markup::of(&AsIs {
                    text: self.comments(text),
                })),
                Node::Element {
                    tag,
                    attrs,
                    children,
                } if tag == "span" => {
                    let class = attr(attrs, "class").unwrap_or_default().to_string();
                    let text = match children.as_slice() {
                        // Only a comment has comments: "# a" can be a string
                        [Node::Text(text)] if !matches!(class.as_str(), "c1" | "cm" | "sd") => {
                            Markup::of(&AsIs { text: text.clone() })
                        }
                        _ => self.tokens(children)?,
                    };
                    Ok(Markup::of(&Span { class, text }))
                }
                Node::Element { tag, children, .. } if tag == "code" => self.tokens(children),
                Node::Element { tag, .. } => Err(format!("<{tag}> inside a code sample")),
            })
            .collect();
        Ok(Markup::each(parts?))
    }

    /// A diagram with its labels in Japanese. Labels are between the lines and the arrows, two spaces or ` : `. A path
    /// (`pages/article.rs`) is not a label.
    fn diagram(&mut self, text: &str) -> String {
        let is_line = |c: char| c.is_whitespace() || "│├└─↓←→".contains(c);
        let mut out = String::new();
        let mut rest = text;
        loop {
            let (line, after) = rest.split_at(rest.find(|c| !is_line(c)).unwrap_or(rest.len()));
            out.push_str(line);
            if after.is_empty() {
                return out;
            }
            if let Some(after) = after.strip_prefix(": ").filter(|_| line.ends_with(' ')) {
                out.push_str(": ");
                rest = after;
                continue;
            }
            let end = after.char_indices().map(|(at, _)| at).find(|at| {
                let here = &after[*at..];
                here.starts_with('\n')
                    || here.starts_with("  ")
                    || here.starts_with(" : ")
                    || here.strip_prefix(' ').is_some_and(|next| {
                        next.starts_with(|c| !char::is_whitespace(c) && is_line(c))
                    })
            });
            let (label, after) = after.split_at(end.unwrap_or(after.len()));
            let path = !label.contains(' ') && label.contains(['.', '/']);
            if path || !label.contains(char::is_alphabetic) {
                out.push_str(label);
            } else {
                let japanese = self.japanese(label.to_string());
                out.push_str(&japanese);
                // What follows on the line stays below what it was below: a Japanese character is about 5/3 as wide
                let width = |text: &str| {
                    text.chars()
                        .map(|c| if c.is_ascii() { 3 } else { 5 })
                        .sum::<usize>()
                        .div_ceil(3)
                };
                if !after.is_empty() && !after.starts_with('\n') {
                    out.push_str(&" ".repeat(width(label).saturating_sub(width(&japanese))));
                }
            }
            rest = after;
        }
    }

    /// Code with its comments in Japanese: from `// `, `/// `, `# ` or `/* ` at the start of a line or after a space, to the end of
    /// the line (or to `*/`).
    fn comments(&mut self, code: &str) -> String {
        let mut out = String::new();
        for line in code.split_inclusive('\n') {
            let start = ["// ", "/// ", "# ", "/* "]
                .iter()
                .filter_map(|mark| {
                    line.match_indices(mark).map(|(at, _)| at).find(|at| {
                        line[..*at]
                            .chars()
                            .next_back()
                            .is_none_or(char::is_whitespace)
                    })
                })
                .min();
            let (before, comment) = line.split_at(start.unwrap_or(line.len()));
            let end = comment
                .find("*/")
                .filter(|_| comment.starts_with("/*"))
                .map_or(comment.trim_end().len(), |at| at + 2);
            let (comment, after) = comment.split_at(end);
            out.push_str(before);
            out.push_str(&if comment.contains(char::is_alphabetic) {
                self.japanese(comment.to_string())
            } else {
                comment.to_string()
            });
            out.push_str(after);
        }
        out
    }
}

fn render_line(text: &str) -> Markup {
    // The title of a note comes first in it
    if let Some((title, rest)) = text
        .strip_prefix("__")
        .and_then(|text| text.split_once("__"))
    {
        return Markup::each([
            Markup::of(&Bold {
                text: text::inline(Lang::Ja, title),
            }),
            text::inline(Lang::Ja, rest),
        ]);
    }
    text::inline(Lang::Ja, text)
}

/// Adds a node of a line to `out` with marks, and says whether it has words outside code.
fn marks(node: &Node, out: &mut String) -> Result<bool, String> {
    let (tag, attrs, children) = match node {
        Node::Text(text) => {
            for c in text.chars() {
                if matches!(c, '\\' | '`' | '*' | '[' | '{') {
                    out.push('\\');
                }
                out.push(c);
            }
            return Ok(text.contains(char::is_alphabetic));
        }
        Node::Element {
            tag,
            attrs,
            children,
        } => (tag.as_str(), attrs, children),
    };
    if tag == "code" {
        let [Node::Text(code)] = children.as_slice() else {
            return Err("<code> in a line holds something besides text".to_string());
        };
        let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let (mark, space) = ("`".repeat(longest + 1), if longest > 0 { " " } else { "" });
        out.push_str(&format!("{mark}{space}{code}{space}{mark}"));
        return Ok(false);
    }
    let (open, close) = match tag {
        "strong" => ("**", "**".to_string()),
        "b" => ("__", "__".to_string()),
        "a" => (
            "[",
            format!("]({})", attr(attrs, "href").ok_or("<a> without href")?),
        ),
        other => return Err(format!("<{other}> inside a line of text")),
    };
    out.push_str(open);
    let mut words = false;
    for child in children {
        words |= marks(child, out)?;
    }
    out.push_str(&close);
    Ok(words)
}

/// Text as it is.
struct AsIs {
    text: String,
}
hermet::template!(AsIs, "components/text/plain.html");
struct Span {
    class: String,
    text: Markup,
}
hermet::template!(Span, "components/guide/translation/span.html");
struct Bold {
    text: Markup,
}
hermet::template!(Bold, "components/guide/translation/bold.html");
struct Paragraph {
    text: Markup,
}
hermet::template!(Paragraph, "components/guide/translation/paragraph.html");
struct ParagraphId {
    id: String,
    text: Markup,
}
hermet::template!(
    ParagraphId,
    "components/guide/translation/paragraph_id.html"
);
struct Heading2 {
    text: Markup,
}
hermet::template!(Heading2, "components/guide/translation/heading2.html");
struct Heading2Id {
    id: String,
    text: Markup,
}
hermet::template!(Heading2Id, "components/guide/translation/heading2_id.html");
struct Heading3 {
    id: String,
    text: Markup,
}
hermet::template!(Heading3, "components/guide/translation/heading3.html");
struct List {
    text: Markup,
}
hermet::template!(List, "components/guide/translation/list.html");
struct Numbered {
    text: Markup,
}
hermet::template!(Numbered, "components/guide/translation/numbered.html");
struct Steps {
    text: Markup,
}
hermet::template!(Steps, "components/guide/translation/steps.html");
struct Item {
    text: Markup,
}
hermet::template!(Item, "components/guide/translation/item.html");
struct Table {
    label: String,
    text: Markup,
}
hermet::template!(Table, "components/guide/translation/table.html");
struct TableHead {
    text: Markup,
}
hermet::template!(TableHead, "components/guide/translation/table_head.html");
struct TableBody {
    text: Markup,
}
hermet::template!(TableBody, "components/guide/translation/table_body.html");
struct Row {
    text: Markup,
}
hermet::template!(Row, "components/guide/translation/row.html");
struct HeaderCell {
    text: Markup,
}
hermet::template!(HeaderCell, "components/guide/translation/header_cell.html");
struct Cell {
    label: String,
    text: Markup,
}
hermet::template!(Cell, "components/guide/translation/cell.html");
struct Note {
    text: Markup,
}
hermet::template!(Note, "components/guide/translation/note.html");
struct NoteId {
    id: String,
    text: Markup,
}
hermet::template!(NoteId, "components/guide/translation/note_id.html");
struct NoteKind {
    kind: String,
    text: Markup,
}
hermet::template!(NoteKind, "components/guide/translation/note_kind.html");
struct Sample {
    class: String,
    text: Markup,
}
hermet::template!(Sample, "components/guide/translation/sample.html");
struct SampleFile {
    class: String,
    file: Markup,
    text: Markup,
}
hermet::template!(SampleFile, "components/guide/translation/sample_file.html");
struct Code {
    lang: String,
    class: String,
    text: Markup,
}
hermet::template!(Code, "components/guide/translation/code.html");
struct CodePlain {
    text: Markup,
}
hermet::template!(CodePlain, "components/guide/translation/code_plain.html");

#[cfg(test)]
mod tests {
    use super::*;
    use hermet::Template;

    const HTML: &str = r#"<h2 id="a">Two <code>x</code></h2><ul><li><strong>Big</strong> news, see <a href="/faq#css">this</a>.</li><li><code>Shared</code></li></ul>"#;

    /// A file with a name, a title and a summary, and these texts.
    fn words(texts: &'static str) -> Words {
        Words::read(Box::leak(
            format!("Name\n名前\n\nName\n題名\n\nSummary\n概要\n\n{texts}").into_boxed_str(),
        ))
        .unwrap()
    }

    #[test]
    fn the_words_replace_the_text() {
        let html = words("Two `x`\n2つの`x`\n\n**Big** news, see [this](/faq#css).\n[これ](/faq#css)は**大きな**ニュースです。\n").fill(HTML).unwrap().to_html().replace('\n', "");
        assert_eq!(
            html,
            r#"<h2 id="a">2つの<code>x</code></h2><ul><li><a href="/ja/faq#css">これ</a>は<strong>大きな</strong>ニュースです。</li><li><code>Shared</code></li></ul>"#
        );
    }

    /// The same English can have another Japanese as the name, as the title and in the text.
    #[test]
    fn a_name_has_a_place_of_its_own() {
        let words = words("Name\n氏名");
        assert_eq!(
            words.names(["Name", "Name", "Summary"]),
            Ok(["名前", "題名", "概要"])
        );
        assert!(words
            .names(["Name", "New name", "Summary"])
            .unwrap_err()
            .ends_with("\nNew name"));
        assert_eq!(
            words.fill("<p>Name</p>").unwrap().to_html().trim(),
            "<p>氏名</p>"
        );
    }

    /// The English changed: the text is missing under its new words, and the Japanese of the old ones is not used.
    #[test]
    fn a_change_to_the_english_stops() {
        let why = |texts| words(texts).fill(HTML).err().unwrap();
        assert!(why("Two `y`\n2つの`y`")
            .contains("no Japanese for these texts of the chapter:\nTwo `x`\n**Big** news"));
        assert_eq!(
            why("Two `x`\n2つの`x`\n\n**Big** news, see [this](/faq#css).\nニュース\n\nOld\n古い"),
            "the chapter no longer has these texts:\nOld"
        );
    }

    #[test]
    fn only_the_comments_of_a_code_sample_change() {
        let html = r##"<x-code class="doc-code"><pre class="highlight" data-lang="text"><code class="language-text">get("https://a.b"); // Get it
let id = /* the row */; // 200
</code></pre></x-code><x-code class="doc-code"><pre class="highlight" data-lang="rust"><code class="language-rust"><span class="s">"# a"</span> <span class="c1">// One
// Two
</span><span class="sd">/// A badge
</span><span class="k">pub</span> <span class="k">struct</span> <span class="nc">Badge</span></code></pre></x-code>"##;
        let words = words("// Get it\n// 取得する\n\n/* the row */\n/* 行 */\n\n// One\n// 1\n\n// Two\n// 2\n\n/// A badge\n/// バッジ");
        let expected = html
            .replace("Get it", "取得する")
            .replace("the row", "行")
            .replace("One", "1")
            .replace("Two", "2")
            .replace("A badge", "バッジ")
            .replace(['"'], "&#34;");
        assert_eq!(
            words.fill(html).unwrap().to_html().replace(['"'], "&#34;"),
            expected
        );
    }

    #[test]
    fn only_the_labels_of_a_diagram_change() {
        let html = |text: &str| {
            format!(
                r#"<x-code class="doc-code doc-diagram"><pre class="highlight" data-lang="text"><code class="language-text">{text}</code></pre></x-code>"#
            )
        };
        let words =
            words("One page\nページ\n\nparts of it: a.rs\nそのパーツ: a.rs\n\noptional\n任意");
        let english = "One page → a.rs\n├─ One page : a/b.rs\n├─ optional  : a.rs\n└── a/   ← parts of it: a.rs\n    a.css  optional\n";
        let japanese = "ページ    → a.rs\n├─ ページ    : a/b.rs\n├─ 任意      : a.rs\n└── a/   ← そのパーツ: a.rs\n    a.css  任意\n";
        assert_eq!(
            words.fill(&html(english)).unwrap().to_html(),
            html(japanese)
        );
    }

    #[test]
    fn a_file_that_is_not_pairs_stops() {
        assert!(Words::read("One\n\nTwo\n2")
            .err()
            .unwrap()
            .ends_with("\nOne"));
        assert!(Words::read("One\n1\nTwo\n2").is_err());
        assert!(Words::read("One\n1").is_err());
        assert_eq!(
            Words::read("A\n1\n\nB\n1\n\nC\n1\n\nOne\n1\n\nOne\n一")
                .err()
                .unwrap(),
            "twice: One"
        );
    }

    #[test]
    fn fill_nodes_collects_top_level_headings_matching_llms_headings() {
        let html = r#"<h2 id="a">Two <code>x</code></h2><div class="doc-note"><h2 id="nested">Nested</h2></div><h3 id="b">In English</h3>"#;
        let words = words(
            "Two `x`\n2つの`x`と\\*\n\nNested\n入れ子\n\nIn English\n{en:Hermet `v1`}について",
        );
        let nodes = parse(html).unwrap();
        let (markup, headings) = words.fill_nodes(&nodes).unwrap();
        assert_eq!(headings, crate::llms::headings(&markup.to_html()).unwrap());
        assert_eq!(
            headings,
            vec![
                ("2", "a".to_string(), "2つのxと*".to_string()),
                ("3", "b".to_string(), "Hermet v1について".to_string()),
            ]
        );
    }

    #[test]
    fn fill_nodes_rejects_unsupported_tags_in_headings() {
        let nodes = parse(r#"<h2 id="a">Title</h2>"#).unwrap();
        for (translated, expected) in [
            ("**太字**", "<strong> inside code"),
            ("[リンク](/faq)", "<a> inside code"),
            ("{en:[Link](/faq)}", "<a> inside code"),
            ("__見出し__続き", "<b> inside code"),
        ] {
            let w = words(Box::leak(format!("Title\n{translated}").into_boxed_str()));
            assert_eq!(w.fill_nodes(&nodes).err().unwrap(), expected);
        }
    }
}
