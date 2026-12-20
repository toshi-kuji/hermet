//! Native render program only. Keep the printable figures in the manuscripts.
//! A caption alone is not enough: the book numbers tables and transcripts too.
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use std::{collections::BTreeMap, fmt::Write, fs, io, path::Path};
use unicode_width::UnicodeWidthChar;

const DIAGRAMS: &str = include_str!("diagrams.txt");

#[derive(Default)]
pub struct Figures {
    // The three illustrated spreads have their own artwork in public/figures.
    files: BTreeMap<String, Option<String>>,
}

impl Figures {
    pub fn illustrate(&mut self, body: &str, lang: &str) -> io::Result<String> {
        let mut out = String::new();
        let mut cursor = 0;
        let (prefix, sep) = if lang == "ja" {
            ("図", "　")
        } else {
            ("Figure ", "  ")
        };
        for (event, range) in Parser::new(body).into_offset_iter() {
            let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = event else {
                continue;
            };
            if info.as_ref() != "text" {
                continue;
            }
            let tail = body[range.end..].trim_start();
            let Some((id, caption)) = tail
                .strip_prefix(prefix)
                .and_then(|line| line.split_once(sep))
            else {
                continue;
            };
            if !DIAGRAMS.split_ascii_whitespace().any(|n| n == id) {
                continue;
            }
            let block = &body[range.clone()];
            let Some(source) = block
                .strip_prefix("```text")
                .and_then(|s| s.strip_suffix("```"))
                .map(|s| s.trim_matches(['\r', '\n']))
            else {
                continue;
            };
            let name = format!("{lang}-{id}");
            let (images, svg) = if let Some(alt) = illustration(lang, id) {
                (
                    format!(
                        "![{alt}](/figures/{name}-wide.svg)![{alt}](/figures/{name}-small.svg)"
                    ),
                    None,
                )
            } else {
                let alt = alternative(source);
                (
                    format!("![{alt}](/figures/{name}.svg)"),
                    Some(draw(source, lang)),
                )
            };
            if self.files.insert(name, svg).is_some() {
                return Err(io::Error::other(format!("duplicate diagram {id}")));
            }
            out.push_str(&body[cursor..range.start]);
            write!(out, "{images}\n\n**{prefix}{id}** ").unwrap();
            cursor = body.len() - caption.len();
        }
        out.push_str(&body[cursor..]);
        Ok(out)
    }

    pub fn write(self, root: &Path) -> io::Result<()> {
        let dir = root.join("figures");
        fs::create_dir_all(&dir)?;
        for lang in ["en", "ja"] {
            for id in DIAGRAMS.split_ascii_whitespace() {
                let name = format!("{lang}-{id}");
                match self.files.get(&name) {
                    Some(Some(svg)) => fs::write(dir.join(format!("{name}.svg")), svg)?,
                    Some(None) => (),
                    None => return Err(io::Error::other(format!("missing diagram {name}"))),
                }
            }
        }
        Ok(())
    }
}

fn illustration(lang: &str, id: &str) -> Option<&'static str> {
    Some(match (lang, id) {
        ("ja", "1-20") => "Gate は訪問者を確認し、Renderer には /books/1 だけを渡す。Renderer は共有 HTML を返す。",
        ("ja", "1-21") => "鈴木さんには共有の商品ページ、あいさつ、カート（5）の順で、1つのレスポンスが届く。",
        ("ja", "1-22") => "鈴木さんのために生成した共有 HTML を田中さんにも使う。Gate はあいさつとカートを一人ずつ用意する。",
        ("en", "1-20") => "Gate checks the visitor and sends only /books/1 to Renderer, which returns the shared HTML.",
        ("en", "1-21") => "Suzuki receives the book page, greeting and cart count in that order in one response.",
        ("en", "1-22") => "Tanaka gets the same shared HTML as Suzuki. Gate prepares a separate greeting and cart count for each reader.",
        _ => return None,
    })
}

// Preserve labels and reading order. Escape Markdown punctuation so a label
// like [Send], <form> or a backtick cannot change the surrounding Markdown.
fn alternative(source: &str) -> String {
    let mut alt = String::new();
    for line in source.lines() {
        let line = line.replace(['─', '│', '┘', '└', '┬', '┴', '├', '┌', '┐', '┤'], " ");
        if line.trim().is_empty() {
            continue;
        }
        if !alt.is_empty() {
            alt.push_str(" · ")
        }
        for ch in line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
        {
            if ch.is_ascii_punctuation() {
                alt.push('\\')
            }
            alt.push(ch);
        }
    }
    alt
}

fn escape(label: &str) -> String {
    label
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

// The manuscript uses a cell grid. A Japanese character occupies two cells.
// Draw the connectors as paths so the baseline and box corners do not depend
// on the reader's installed fonts.
const CELL: usize = 9;
const ROW: usize = 30;
const PAD: usize = 24;
const THEME: &str = r#"<style>
svg { --paper:#fff; --ink:#182438; --accent:#a84400; --wash:#fdecdd; --return:#08794c }
@media (prefers-color-scheme:dark) {
  svg { --paper:#111827; --ink:#cbd1da; --accent:#ffac52; --wash:#39291f; --return:#53deb0 }
}
text { font:15px ui-monospace,monospace; fill:var(--ink) }
.lead { font-weight:bold; fill:var(--accent) }
path { fill:none; stroke:var(--ink); stroke-width:1.6; stroke-linecap:round; stroke-linejoin:round }
.next { stroke:var(--accent) }
.back { stroke:var(--return) }
</style>"#;

fn width(label: &str) -> usize {
    label
        .chars()
        .filter_map(UnicodeWidthChar::width)
        .sum::<usize>()
        * CELL
}

fn draw(source: &str, lang: &str) -> String {
    let lines = source.lines().collect::<Vec<_>>();
    let w = lines.iter().map(|s| width(s.trim_end())).max().unwrap_or(0) + 2 * PAD;
    let h = lines.len() * ROW + 2 * PAD;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" lang="{lang}">
{THEME}
<rect width="100%" height="100%" fill="var(--paper)"/>"#
    );
    // A few sketches pad the right border by hand. Align it to the
    // top corner even when the manuscript is a cell off.
    let frame = lines
        .iter()
        .find(|s| s.starts_with("┌─") && s.ends_with('┐'))
        .map(|s| PAD + width(s) - CELL);
    for (row, line) in lines.iter().enumerate() {
        let y = PAD + row * ROW + ROW / 2;
        let mut x = PAD;
        let line = line.trim_end();
        let mut rest = line;
        let lead = (row == 0 || lines[row - 1].is_empty())
            && !line.contains(|c| connector(c).is_some() || c == '─');
        while let Some(ch) = rest.chars().next() {
            if ch.is_whitespace() {
                x += ch.width().unwrap_or(0) * CELL;
                rest = &rest[ch.len_utf8()..];
            } else if ch == '─' {
                let next = rest.trim_start_matches('─');
                let length = (rest.len() - next.len()) / ch.len_utf8() * CELL;
                let class = if next.starts_with(['→', '▶']) {
                    "next"
                } else if line[..line.len() - rest.len()].ends_with(['←', '◀']) {
                    "back"
                } else {
                    ""
                };
                write!(svg, r#"<path class="{class}" d="M{x} {y}h{length}"/>"#).unwrap();
                x += length;
                rest = next;
            } else if let Some((class, d)) = connector(ch) {
                if rest == "│" && line.starts_with('│') {
                    x = frame.unwrap_or(x);
                }
                write!(svg, r#"<path class="{class}" d="M{x} {y}{d}"/>"#).unwrap();
                x += CELL;
                rest = &rest[ch.len_utf8()..];
            } else {
                let end = rest
                    .find(|c| connector(c).is_some() || c == '─' || c == '　')
                    .unwrap_or(rest.len());
                let label = rest[..end].split("  ").next().unwrap().trim_end();
                let len = width(label);
                if lead {
                    write!(
                        svg,
                        r#"<rect x="{}" y="{}" width="{}" height="26" rx="5" fill="var(--wash)"/>"#,
                        x - 6,
                        y - 13,
                        len + 12
                    )
                    .unwrap();
                }
                let class = if lead { "lead" } else { "" };
                let baseline = y + 5;
                let label_xml = escape(label);
                write!(svg, r#"<text class="{class}" x="{x}" y="{baseline}" textLength="{len}" lengthAdjust="spacingAndGlyphs">{label_xml}</text>"#).unwrap();
                x += len;
                rest = &rest[label.len()..];
            }
        }
    }
    svg.push_str("</svg>");
    svg
}

// Coordinates start on the left edge, halfway down a 9 by 30 cell.
fn connector(ch: char) -> Option<(&'static str, &'static str)> {
    Some(match ch {
        '│' => ("", "m4 -15v30"),
        '└' => ("", "m4 -15v11q0 4 4 4h1"),
        '┘' => ("", "q4 0 4 -4v-11"),
        '┌' => ("", "m4 15v-11q0 -4 4 -4h1"),
        '┐' => ("", "q4 0 4 4v11"),
        '├' => ("", "m4 -15v30m0 -15h5"),
        '┤' => ("", "h4m0 -15v30"),
        '┬' => ("", "h9m-5 0v15"),
        '┴' => ("", "h9m-5 0v-15"),
        '→' | '▶' => ("next", "h9m-5 -5l5 5 -5 5"),
        '←' | '◀' => ("back", "h9m-4 -5l-5 5 5 5"),
        '↓' | '▼' => ("next", "m4 -11v22m-5 -5l5 5 5 -5"),
        '↙' => ("next", "m9 -5l-9 10v-7m0 7h7"),
        '↘' => ("next", "m0 -5l9 10v-7m0 7h-7"),
        '↑' => ("back", "m4 11v-22m-5 5l5 -5 5 5"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_selected_text_blocks_with_a_numbered_caption_become_figures() {
        let manuscript = r#"```text
hermet dev kv
```

図21-6　コマンド

| 名称 | 数 |
| ---- | -- |
| 本   | 1  |

図27-4　一覧

```rust
let n = 1;
```

図1-3　Rust

```sh
hermet dev
```

図1-3　手順

```text
plain text
```

図1-3はこの次です。
"#;
        let mut figures = Figures::default();
        assert_eq!(figures.illustrate(manuscript, "ja").unwrap(), manuscript);
        assert!(figures.files.is_empty());
    }

    #[test]
    fn the_two_editions_keep_their_own_labels_and_captions() {
        let mut figures = Figures::default();
        let ja = "```text\n本A → [注文]\n```\n\n図1-3　受け付ける\n";
        let en = "```text\r\nA → <form> & B\r\n```\r\n\r\nFigure 1-3  The `form`\r\n";
        let page = figures.illustrate(ja, "ja").unwrap();
        assert!(page.contains(r"![本A → \[注文\]](/figures/ja-1-3.svg)"));
        assert!(page.ends_with("**図1-3** 受け付ける\n"));
        let page = figures.illustrate(en, "en").unwrap();
        assert!(page.ends_with("**Figure 1-3** The `form`\r\n"));
        let svg = figures.files["en-1-3"].as_ref().unwrap();
        assert!(svg.contains("&lt;form&gt; &amp; B"));
        assert!(!svg.contains('→'));
        assert!(svg.contains(r#"<path class="next""#));
        assert_eq!(width("本A"), 3 * CELL);
        assert!(figures.illustrate(ja, "ja").is_err());
    }
}
