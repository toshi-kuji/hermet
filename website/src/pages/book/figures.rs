//! Native render program only. Keep the printable figures in the manuscripts.
//! A caption alone is not enough: the book numbers tables and transcripts too.
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use std::{collections::BTreeMap, fmt::Write, fs, io, path::Path};
use unicode_width::UnicodeWidthChar;

const DIAGRAMS: &str = include_str!("diagrams.txt");

#[derive(Default)]
pub struct Figures {
    // The illustrated figures have their own artwork in art/figures.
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
        let artwork = Path::new(env!("CARGO_MANIFEST_DIR")).join("art/figures");
        let dir = root.join("figures");
        fs::create_dir_all(&dir)?;
        for lang in ["en", "ja"] {
            for id in DIAGRAMS.split_ascii_whitespace() {
                let name = format!("{lang}-{id}");
                match self.files.get(&name) {
                    Some(Some(svg)) => fs::write(dir.join(format!("{name}.svg")), svg)?,
                    Some(None) => {
                        for size in ["wide", "small"] {
                            let file = format!("{name}-{size}.svg");
                            fs::copy(artwork.join(&file), dir.join(&file)).map_err(|e| {
                                io::Error::new(e.kind(), format!("art/figures/{file}: {e}"))
                            })?;
                        }
                    }
                    None => return Err(io::Error::other(format!("missing diagram {name}"))),
                }
            }
        }
        Ok(())
    }
}

fn parse_view_box(svg: &str) -> Result<(u32, u32), String> {
    let start = svg.find("<svg").ok_or("missing <svg> start tag")?;
    let end = svg[start..]
        .find('>')
        .map(|off| start + off)
        .ok_or("unclosed <svg> start tag")?;
    let tag = &svg[start..end];
    let attr = tag
        .find("viewBox=\"")
        .ok_or("missing viewBox attribute on <svg>")?;
    let val_start = attr + "viewBox=\"".len();
    let val_len = tag[val_start..]
        .find('"')
        .ok_or("unclosed viewBox attribute")?;
    let parts: Vec<&str> = tag[val_start..val_start + val_len]
        .split_ascii_whitespace()
        .collect();
    if parts.len() != 4 {
        return Err(format!("invalid viewBox: {:?}", &tag[val_start..val_start + val_len]));
    }
    let w: u32 = parts[2]
        .parse()
        .map_err(|_| format!("non-integer viewBox width: {:?}", parts[2]))?;
    let h: u32 = parts[3]
        .parse()
        .map_err(|_| format!("non-integer viewBox height: {:?}", parts[3]))?;
    if w == 0 || h == 0 || w > 9999 || h > 9999 {
        return Err(format!("viewBox dimensions out of range: {w}x{h}"));
    }
    Ok((w, h))
}

fn svg_dimensions(file: &str) -> Result<(u32, u32), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("art/figures")
        .join(file);
    let svg = fs::read_to_string(&path).map_err(|e| format!("art/figures/{file}: {e}"))?;
    parse_view_box(&svg).map_err(|e| format!("art/figures/{file}: {e}"))
}

/// Rewrites compiled book HTML so illustrated `-wide.svg`/`-small.svg` pairs become a single
/// `<picture>` element with intrinsic dimensions and lazy loading, and single-SVG diagrams
/// carry `loading="lazy"` and `decoding="async"`.
pub fn enhance_html(html: &str) -> Result<String, String> {
    enhance_html_with(html, svg_dimensions)
}

fn enhance_html_with(
    html: &str,
    mut dims: impl FnMut(&str) -> Result<(u32, u32), String>,
) -> Result<String, String> {
    const PREFIX: &str = r#"<img src="/figures/"#;
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    while let Some(rel) = html[cursor..].find(PREFIX) {
        let pos = cursor + rel;
        out.push_str(&html[cursor..pos]);
        let file_start = pos + PREFIX.len();
        let file_end = file_start
            + html[file_start..]
                .find('"')
                .ok_or("unclosed src attribute on figure <img>")?;
        let file = &html[file_start..file_end];
        let tag_end = file_end
            + html[file_end..]
                .find('>')
                .ok_or("unclosed figure <img> tag")?;
        let rest_attrs = &html[file_end + 1..tag_end];
        let after_tag = tag_end + 1;

        if let Some(stem) = file.strip_suffix("-wide.svg") {
            let small_file = format!("{stem}-small.svg");
            let expected_small = format!(r#"<img src="/figures/{small_file}""#);
            if !html[after_tag..].starts_with(&expected_small) {
                return Err(format!(
                    "expected {small_file} immediately after {file}"
                ));
            }
            let small_tag_end = after_tag
                + html[after_tag..]
                    .find('>')
                    .ok_or("unclosed small figure <img> tag")?
                + 1;
            let (wide_w, wide_h) = dims(file)?;
            let (small_w, small_h) = dims(&small_file)?;
            write!(
                out,
                r#"<picture><source media="(max-width: 700px)" srcset="/figures/{small_file}" width="{small_w}" height="{small_h}"><img src="/figures/{file}"{rest_attrs} width="{wide_w}" height="{wide_h}" loading="lazy" decoding="async"></picture>"#
            )
            .unwrap();
            cursor = small_tag_end;
        } else if file.ends_with("-small.svg") {
            return Err(format!("unexpected standalone {file} without preceding wide variant"));
        } else {
            write!(
                out,
                r#"<img src="/figures/{file}"{rest_attrs} loading="lazy" decoding="async">"#
            )
            .unwrap();
            cursor = after_tag;
        }
    }
    out.push_str(&html[cursor..]);
    Ok(out)
}

fn illustration(lang: &str, id: &str) -> Option<&'static str> {
    Some(match (lang, id) {
        ("ja", "1-11") => "1人目が表紙を頼むと、近くの拠点が書店から画像を取り寄せて保存する。2人目にはその拠点からコピーを返す。",
        ("ja", "1-18") => "田中さん用のページを丸ごと保存すると、鈴木さんが同じ /books/1 を開いたときに田中さんの名前とカートの2冊が表示されてしまう。",
        ("ja", "1-19") => "共有する商品ページには書名、著者、価格を載せ、あいさつとカートの冊数を入れる場所を空けておく。",
        ("ja", "1-20") => "Gate は訪問者を確認し、Shared Renderer には /books/1 だけを渡す。Shared Renderer は共有 HTML を返す。",
        ("ja", "1-21") => "鈴木さんには共有の商品ページ、あいさつ、カート（5）の順で、1つのレスポンスが届く。",
        ("ja", "1-22") => "鈴木さんのために生成した共有 HTML を田中さんにも使う。Gate はあいさつとカートを一人ずつ用意する。",
        ("ja", "10-12") => "ブラウザから Gate に届いた GET /clock は、キャッシュにないため Shared Renderer まで進む。生成した HTML をエッジに60秒保存し、Gate はブラウザに private, no-store で返す。",
        ("ja", "10-13") => "Gate はエッジに保存された有効な HTML を取得し、ブラウザに private, no-store で返す。Shared Renderer は呼ばれず、表示時刻は前回と同じ。",
        ("ja", "11-5") => "ページ作成時刻は10時のまま。Server Island が届くと「アクセス時刻を確認中です。」の行が15時のアクセス時刻に変わる。",
        ("ja", "13-3") => "「はじめてのRust」は2冊、「Cloudflare入門」は1冊。各本の増やすボタンと戻すボタンは、その本の count だけを操作する。",
        ("ja", "29-9") => "印刷係が依頼票7番を D1 に記録したあと、完了を知らせる前に処理が中断する。行は残り、キューから同じ7番が再配達される。",
        ("ja", "33-3") => "あきさんのブラウザ内の Service Worker は、端末の Cache Storage と通信先のサイトにアクセスできる。Cloudflare Workers は書店側で必要に応じて動く。",
        ("ja", "34-1") => "全員が /books/1 で同じ本と価格を見る。ヘッダーには田中さんならカート2冊、鈴木さんなら5冊、初めての人にはログインの案内が出る。",
        ("en", "1-11") => "The edge fetches the cover from the store for the first reader and saves a copy. It serves the second reader from that copy.",
        ("en", "1-18") => "Caching the whole /books/1 page for Tanaka exposes Tanaka’s greeting and cart count of 2 to Suzuki.",
        ("en", "1-19") => "The shared product page contains the title, author and price. It reserves space for each reader’s greeting and cart count.",
        ("en", "1-20") => "Gate checks the visitor and sends only /books/1 to the Shared Renderer, which returns the shared HTML.",
        ("en", "1-21") => "Suzuki receives the book page, greeting and cart count in that order in one response.",
        ("en", "1-22") => "Tanaka gets the same shared HTML as Suzuki. Gate prepares a separate greeting and cart count for each reader.",
        ("en", "10-12") => "On a miss, GET /clock goes through Gate and the edge cache to the Shared Renderer. The edge stores the generated HTML for 60 seconds. Gate replies to the browser with private, no-store.",
        ("en", "10-13") => "On a hit, the edge returns saved HTML to Gate without calling the Shared Renderer. Gate replies with private, no-store. The clock shows the cached time.",
        ("en", "11-5") => "The page creation time stays at 10:00:00. The Server Island replaces “Checking access time…” with the access time of 15:00:00.",
        ("en", "13-3") => "Rust for Beginners has a count of 2 and Introduction to Cloudflare has 1. Each pair of add and reset buttons controls only its own book’s count.",
        ("en", "29-9") => "The print handler writes ticket 7 to D1 and stops before it can confirm completion. The row remains and the queue delivers ticket 7 again.",
        ("en", "33-3") => "The Service Worker in Aki’s browser can use local Cache Storage or reach the store over the network. Cloudflare Workers run on the store side when needed.",
        ("en", "34-1") => "Everyone sees the same book and price at /books/1. The header shows Tanaka a cart count of 2, Suzuki a count of 5 and a new visitor a sign-in link.",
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

    #[test]
    fn parse_view_box_extracts_integer_dimensions_and_rejects_invalid() {
        assert_eq!(
            parse_view_box(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 740 468">"#),
            Ok((740, 468)),
        );
        assert!(parse_view_box("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>").is_err());
        assert!(parse_view_box("<svg viewBox=\"0 0 740.5 468\"></svg>").is_err());
        assert!(parse_view_box("<svg viewBox=\"0 0 0 468\"></svg>").is_err());
        assert!(parse_view_box("<svg viewBox=\"0 0 10000 468\"></svg>").is_err());
    }

    #[test]
    fn enhance_html_rewrites_illustrated_pairs_and_single_diagrams() {
        let input = concat!(
            r#"<p><img src="/figures/en-1-11-wide.svg" alt="Cache flow"><img src="/figures/en-1-11-small.svg" alt="Cache flow"></p>"#,
            r#"<p><img src="/figures/en-1-1.svg" alt="Simple diagram"></p>"#,
        );
        let rewritten = enhance_html(input).unwrap();
        assert_eq!(
            rewritten,
            concat!(
                r#"<p><picture><source media="(max-width: 700px)" srcset="/figures/en-1-11-small.svg" width="350" height="456"><img src="/figures/en-1-11-wide.svg" alt="Cache flow" width="740" height="468" loading="lazy" decoding="async"></picture></p>"#,
                r#"<p><img src="/figures/en-1-1.svg" alt="Simple diagram" loading="lazy" decoding="async"></p>"#,
            ),
        );
        assert!(hermet::built_html(rewritten).is_ok());

        // Missing paired -small.svg fails loudly
        assert!(enhance_html(r#"<p><img src="/figures/en-1-11-wide.svg" alt="Cache flow"></p>"#).is_err());
        assert!(enhance_html(r#"<p><img src="/figures/en-1-11-small.svg" alt="Cache flow"></p>"#).is_err());
    }
}
