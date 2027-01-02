//! Tests the trusted-HTML check (D29) with randomly generated HTML.
//! Checks that it never panics or hangs, and writes the accepted inputs to `HERMET_TRUSTED_OUT`.
//! `tests/trusted_browser.mjs` loads them in Chromium and compares the structure the check expects with the browser's.

use hermet_syntax::{check_trusted_html, validate_trusted_html};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick<'a>(&mut self, xs: &'a [&'a str]) -> &'a str {
        xs[(self.next() % xs.len() as u64) as usize]
    }
}

const FRAGMENTS: &[&str] = &[
    "<p>",
    "</p>",
    "<div>",
    "</div>",
    "<span>",
    "</span>",
    "<em>",
    "</em>",
    "<strong>",
    "</strong>",
    "<b>",
    "</b>",
    "<i>",
    "</i>",
    "<code>",
    "</code>",
    "<pre>",
    "</pre>",
    "<blockquote>",
    "</blockquote>",
    "<section>",
    "</section>",
    "<h2>",
    "</h2>",
    "<ul>",
    "</ul>",
    "<ol>",
    "</ol>",
    "<li>",
    "</li>",
    "<dl>",
    "</dl>",
    "<dt>",
    "</dt>",
    "<dd>",
    "</dd>",
    "<table>",
    "</table>",
    "<tbody>",
    "</tbody>",
    "<thead>",
    "</thead>",
    "<tr>",
    "</tr>",
    "<td>",
    "</td>",
    "<th>",
    "</th>",
    "<caption>",
    "</caption>",
    "<ruby>",
    "</ruby>",
    "<rt>",
    "</rt>",
    "<figure>",
    "</figure>",
    "<figcaption>",
    "</figcaption>",
    "<br>",
    "<hr>",
    "<a href=\"/law/x/1\">",
    "<a href=\"https://example.com/a?b=1#c\">",
    "<a href=\"#c-a1\">",
    "</a>",
    "<a href=\"javascript:alert(1)\">",
    "<a href=\"java&#115;cript:x\">",
    "<a href=\"//evil.example/\">",
    "<a href=\"/a b\">",
    "<a href=\"/x&amp;y\">",
    "<a href=\"/x?a=1&b=2\">",
    "<a href=\"/x?a&not=1\">",
    "<a href=\"/&#47;evil.example\">",
    "<a href=\"&amp;//evil.example\">",
    "<a href=\" /x\">",
    "<a href=\"/\tx\">",
    "<a href=\"https://ex ample.com/\">",
    "<a href=\"/x\\y\">",
    "<p id=\"c-x1\">",
    "<p id=\"main\">",
    "<p class=\"a b\">",
    "<p class=\"a  b\">",
    "<p title=\"&amp;&lt;\">",
    "<p title=\"&quot;\">",
    "<p title=\"&#34;\">",
    "<p lang=\"ja\">",
    "<td colspan=\"2\">",
    "<th scope=\"row\">",
    "<th scope=\"colgroup\">",
    "<th scope=\"rowgroup\">",
    "<th scope=\"auto\">",
    "<td scope=\"col\">",
    "<td headers=\"c-h1 c-h2\">",
    "<th headers=\"c-h1\">",
    "<td headers=\"h1\">",
    "<td headers=\"\">",
    "<td headers=\"c-h1  c-h2\">",
    "<td headers=\"c-h1\tc-h2\">",
    "<p headers=\"c-h1\">",
    "<ol start=\"3\">",
    "<time datetime=\"2026-01-01\">",
    "</time>",
    // Issue #128: ids in another script and with : . _, aria-label, <img>
    "<p id=\"c-見出し\">",
    "<p id=\"c-fn:1\">",
    "<p id=\"c-A_b.c\">",
    "<p id=\"見出し\">",
    "<p id=\"c-a b\">",
    "<p id=\"c-a&amp;b\">",
    "<p id=\"c-%41\">",
    // Issue #217: what an id refuses is listed (direction characters, a backtick, a control character, % and :~:), and the rest passes
    "<p id=\"c-☎\u{fe0f}\">",
    "<p id=\"c-か\u{3099}\">",
    "<p id=\"c-हिन्दी\">",
    "<p id=\"c-a\u{202e}b\">",
    "<p id=\"c-a`b\">",
    "<p id=\"c-a\u{1}b\">",
    "<p id=\"c-a:~:b\">",
    "<p id=\"c-\">",
    "<a href=\"#c-☎\u{fe0f}\">",
    "<a href=\"#c-a:~:b\">",
    "<a href=\"#c-a%41\">",
    "<a href=\"#c-a\u{200f}b\">",
    "<a href=\"#c-見出し\">",
    "<a href=\"#c-fn:1\">",
    "<a href=\"#見出し\">",
    "<a href=\"#c-a b\">",
    "<a href=\"/記事\">",
    "<a href=\"#c-a?b\">",
    "<a href=\"#c-a/b\">",
    "<section aria-label=\"Footnotes\">",
    "<p aria-label=\"注 &amp; 記\">",
    "<p aria-hidden=\"true\">",
    "<span aria-hidden=\"false\">",
    "<p aria-hidden=\"yes\">",
    "<p aria-hidden=\"TRUE\">",
    "<p aria-hidden=\"\">",
    "<span hidden=\"\">",
    "<span hidden=\"hidden\">",
    "<span hidden=\"until-found\">",
    "<span hidden=\"true\">",
    "<span hidden>",
    "<div role=\"region\" aria-label=\"Table\" tabindex=\"0\">",
    "<pre tabindex=\"0\">",
    "<div tabindex=\"-1\">",
    "<p tabindex=\"0\">",
    "<p role=\"region\">",
    "<div tabindex=\"1\">",
    "<div tabindex=\"\">",
    "<section aria-labelledby=\"c-sec-1 c-sec-2\">",
    "<section aria-labelledby=\"sec-1\">",
    "<section aria-labelledby=\"c-sec-1  c-sec-2\">",
    "<p aria-describedby=\"c-fn:1\">",
    "<p aria-describedby=\"\">",
    "<p aria-describedby=\"c-fn:1\tc-fn:2\">",
    "<p aria-describedby=\"c-a:~:b\">",
    "<p role=\"note\">",
    "<a href=\"#c-fn:1\" role=\"doc-noteref\">",
    "<div role=\"doc-endnotes\">",
    "<a href=\"#c-fnref:1\" role=\"doc-backlink\">",
    "<p role=\"button\">",
    "<p role=\"doc-noteref x\">",
    "<p role=\"\">",
    "<section role=\"doc-endnotes\">",
    "<p role=\"doc-noteref\">",
    "<a role=\"doc-noteref\">",
    "<a href=\"#c-fn:1\" role=\"doc-endnotes\">",
    "<div role=\"doc-backlink\">",
    "<img src=\"/img/a.png\" alt=\"図\">",
    "<img src=\"/img/a.png\" alt=\"\" width=\"10\" height=\"20\">",
    "<img src=\"/a.png\">",
    "<img alt=\"x\">",
    "<img src=\"https://example.com/a.png\" alt=\"x\">",
    "<img src=\"//evil.example/a.png\" alt=\"x\">",
    "<img src=\"a.png\" alt=\"x\">",
    "<img src=\"/a.png\" alt=\"x\" onerror=\"x\">",
    "<img src=\"/a.png\" alt=\"x\" srcset=\"/b.png 2x\">",
    "<img src=\"/a.png\" alt=\"x\"/>",
    "</img>",
    "<p onclick=\"x\">",
    "<p style=\"x\">",
    "<p data-island=\"h\">",
    "<img src=\"/x\">",
    "<svg>",
    "</svg>",
    "<math>",
    "<script>",
    "</script>",
    "<template>",
    "<!-- c -->",
    "<!x>",
    "<?x?>",
    "<P>",
    "</P>",
    "<p >",
    "<p title='x'>",
    "<p title=x>",
    "<br/>",
    "</p x>",
    "text",
    " ",
    "\n",
    "日本語",
    "第一条",
    "&amp;",
    "&lt;",
    "&gt;",
    "&nbsp;",
    "&copy;",
    "&#60;",
    "&",
    "<",
    ">",
    "\"",
    "'",
    "</",
    "<1",
];

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Builds HTML that follows the rules (including deep nesting, tables, lists, and links).
fn gen_flow(rng: &mut Rng, depth: u32, out: &mut String) {
    let n = 1 + rng.next() % 3;
    for _ in 0..n {
        match if depth > 3 { 0 } else { rng.next() % 9 } {
            0 | 1 => {
                let t = rng_pick_block(rng);
                gen_phrasing_block(rng, depth, out, t)
            }
            2 => {
                let t = ["div", "section", "blockquote", "article"][(rng.next() % 4) as usize];
                out.push_str(&format!("<{t}{}>", attrs(rng, t)));
                gen_flow(rng, depth + 1, out);
                out.push_str(&format!("</{t}>"));
            }
            3 => {
                let t = if rng.next() % 2 == 0 { "ul" } else { "ol" };
                out.push_str(&format!("<{t}{}>", attrs(rng, t)));
                for _ in 0..1 + rng.next() % 3 {
                    out.push_str("<li>");
                    if rng.next() % 2 == 0 {
                        gen_phrasing(rng, depth + 1, out)
                    } else {
                        gen_flow(rng, depth + 1, out)
                    }
                    out.push_str("</li>");
                }
                out.push_str(&format!("</{t}>"));
            }
            4 => {
                out.push_str("<table>");
                if rng.next() % 2 == 0 {
                    out.push_str("<caption>表</caption>");
                }
                let sec = ["thead", "tbody", "tfoot"][(rng.next() % 3) as usize];
                out.push_str(&format!("<{sec}>"));
                for _ in 0..1 + rng.next() % 2 {
                    out.push_str("<tr>");
                    for _ in 0..1 + rng.next() % 3 {
                        let c = if rng.next() % 3 == 0 { "th" } else { "td" };
                        out.push_str(&format!("<{c}{}>", attrs(rng, c)));
                        if rng.next() % 2 == 0 {
                            gen_phrasing(rng, depth + 1, out)
                        } else {
                            gen_flow(rng, depth + 1, out)
                        }
                        out.push_str(&format!("</{c}>"));
                    }
                    out.push_str("</tr>");
                }
                out.push_str(&format!("</{sec}></table>"));
            }
            5 => {
                out.push_str("<dl><dt>");
                gen_phrasing(rng, depth + 1, out);
                out.push_str("</dt><dd>");
                gen_flow(rng, depth + 1, out);
                out.push_str("</dd></dl>");
            }
            6 => out.push_str("<hr>"),
            7 => {
                out.push_str("<figure>");
                gen_flow(rng, depth + 1, out);
                out.push_str("<figcaption>図</figcaption></figure>");
            }
            _ => gen_phrasing(rng, depth, out),
        }
    }
}

fn rng_pick_block(rng: &mut Rng) -> &'static str {
    ["p", "h2", "h3", "pre", "p"][(rng.next() % 5) as usize]
}

fn gen_phrasing_block(rng: &mut Rng, depth: u32, out: &mut String, t: &str) {
    out.push_str(&format!("<{t}{}>", attrs(rng, t)));
    gen_phrasing(rng, depth + 1, out);
    out.push_str(&format!("</{t}>"));
}

const TEXTS: &[&str] = &[
    "第一条　この法律は、",
    "text",
    " ",
    "&amp;",
    "&lt;b&gt;",
    "&quot;x&quot;",
    "&#34;x&#34;",
    "&nbsp;",
    "a > b",
    "日本語",
    "\n",
    "'",
];
const HREFS: &[&str] = &[
    "/law/minpo/1",
    "https://elaws.e-gov.go.jp/document?lawid=1",
    "#c-art-2",
    "/a/b?x=1;y=2#c-z",
    "https://example.com",
    // &amp; as a query separator (the browser decodes it to &)
    "https://example.go.jp/law?id=1&amp;art=2",
    "/products?a=1&amp;b=2#c-x",
    // : in a same-site path (added 2026-11-18)
    "/articles/2026:01",
    "/search?time=12:00#c-r",
    // Links to an id on the page (IDS below; Issue #128)
    "#c-見出し-2",
    "#c-fn:1",
    "#c-fnref:1",
    "#c-Section_2.1",
    "#c-1721-ストレージが2種類あった理由",
    // Headings as people write them (IDS below; Issue #217)
    "#c-お問い合わせ-☎\u{fe0f}",
    "#c-家族-👨\u{200d}👩\u{200d}👧",
    "#c-か\u{3099}いと\u{3099}",
    "#c-हिन्दी-शीर्षक",
    "#c-cafe\u{301}",
    "#c-1.2(a)/b?c=d",
];
/// What follows `c-` in an id: other scripts, uppercase, and `:` `.` `_` (Issue #128). A link above names each.
/// And headings as people write them (Issue #217): an emoji with its variation selector, an emoji sequence joined
/// with U+200D, a combining voiced sound mark, Devanagari with a virama, a combining accent, other punctuation.
const IDS: &[&str] = &[
    "見出し-2",
    "fn:1",
    "fnref:1",
    "Section_2.1",
    "1721-ストレージが2種類あった理由",
    "제목",
    "заголовок",
    "عنوان",
    "お問い合わせ-☎\u{fe0f}",
    "家族-👨\u{200d}👩\u{200d}👧",
    "か\u{3099}いと\u{3099}",
    "हिन्दी-शीर्षक",
    "cafe\u{301}",
    "1.2(a)/b?c=d",
];

fn gen_phrasing(rng: &mut Rng, depth: u32, out: &mut String) {
    for _ in 0..1 + rng.next() % 3 {
        match if depth > 5 { 0 } else { rng.next() % 6 } {
            0 | 1 => out.push_str(TEXTS[(rng.next() % TEXTS.len() as u64) as usize]),
            2 => out.push_str("<br>"),
            3 => {
                let role = ["", "", " role=\"doc-noteref\"", " role=\"doc-backlink\""][(rng.next() % 4) as usize];
                out.push_str(&format!("<a href=\"{}\"{role}>", HREFS[(rng.next() % HREFS.len() as u64) as usize]));
                out.push_str(TEXTS[(rng.next() % TEXTS.len() as u64) as usize]);
                out.push_str("</a>");
            }
            4 if rng.next() % 2 == 0 => out.push_str("<img src=\"/img/fig-1.png?v=2&amp;w=640\" alt=\"図1 &quot;構成&quot;\" width=\"640\" height=\"480\">"),
            4 => out.push_str("<ruby>漢<rp>(</rp><rt>かん</rt><rp>)</rp></ruby>"),
            _ => {
                let t = ["em", "strong", "span", "code", "b", "i", "small", "mark", "sub", "sup", "q", "cite", "abbr"][(rng.next() % 13) as usize];
                out.push_str(&format!("<{t}{}>", attrs(rng, t)));
                gen_phrasing(rng, depth + 1, out);
                out.push_str(&format!("</{t}>"));
            }
        }
    }
}

fn attrs(rng: &mut Rng, tag: &str) -> String {
    let mut a = String::new();
    match rng.next() % 8 {
        0 => a.push_str(&format!(" id=\"c-x{}\"", rng.next() % 100)),
        1 => a.push_str(&format!(
            " id=\"c-{}\"",
            IDS[(rng.next() % IDS.len() as u64) as usize]
        )),
        _ => {}
    }
    if tag == "div" && rng.next() % 4 == 0 {
        let role = if rng.next() % 2 == 0 {
            "doc-endnotes"
        } else {
            "region"
        };
        a.push_str(&format!(" role=\"{role}\""));
    } else if tag == "section" && rng.next() % 4 == 0 {
        a.push_str(" role=\"doc-endnotes\"");
    }
    if rng.next() % 8 == 0 {
        a.push_str(" aria-label=\"脚注 &amp; Footnotes\"");
    }
    if rng.next() % 8 == 0 {
        let id1 = IDS[(rng.next() % IDS.len() as u64) as usize];
        if rng.next() % 2 == 0 {
            let id2 = IDS[(rng.next() % IDS.len() as u64) as usize];
            a.push_str(&format!(" aria-labelledby=\"c-{id1} c-{id2}\""));
        } else {
            a.push_str(&format!(" aria-labelledby=\"c-{id1}\""));
        }
    }
    if rng.next() % 8 == 0 {
        let id = IDS[(rng.next() % IDS.len() as u64) as usize];
        a.push_str(&format!(" aria-describedby=\"c-{id}\""));
    }
    if rng.next() % 8 == 0 {
        let v = if rng.next() % 2 == 0 { "true" } else { "false" };
        a.push_str(&format!(" aria-hidden=\"{v}\""));
    }
    if rng.next() % 8 == 0 {
        let v = if rng.next() % 2 == 0 { "" } else { "hidden" };
        a.push_str(&format!(" hidden=\"{v}\""));
    }
    if (tag == "div" || tag == "pre") && rng.next() % 4 == 0 {
        a.push_str(" tabindex=\"0\"");
    }
    if rng.next() % 4 == 0 {
        a.push_str(" class=\"note small\"");
    }
    if rng.next() % 6 == 0 {
        a.push_str(" title=\"&amp; &quot;注&quot;\"");
    }
    if (tag == "td" || tag == "th") && rng.next() % 3 == 0 {
        a.push_str(" colspan=\"2\"");
    }
    if tag == "th" && rng.next() % 3 == 0 {
        let scope = ["row", "col", "rowgroup", "colgroup"][(rng.next() % 4) as usize];
        a.push_str(&format!(" scope=\"{scope}\""));
    }
    if (tag == "td" || tag == "th") && rng.next() % 3 == 0 {
        let id1 = IDS[(rng.next() % IDS.len() as u64) as usize];
        if rng.next() % 2 == 0 {
            a.push_str(&format!(" headers=\"c-x{} c-{id1}\"", rng.next() % 10));
        } else {
            a.push_str(&format!(" headers=\"c-{id1}\""));
        }
    }
    if tag == "ol" && rng.next() % 3 == 0 {
        a.push_str(" start=\"3\"");
    }
    a
}

/// Breaks the input: insert a fragment, delete one character, or leave it as is.
fn mutate(rng: &mut Rng, html: &str) -> String {
    let mut s = html.to_string();
    for _ in 0..rng.next() % 3 {
        let positions: Vec<usize> = s.char_indices().map(|(i, _)| i).chain([s.len()]).collect();
        let at = positions[(rng.next() % positions.len() as u64) as usize];
        if rng.next() % 2 == 0 {
            s.insert_str(at, rng.pick(FRAGMENTS));
        } else if at < s.len() {
            let c = s[at..].chars().next().unwrap();
            s.replace_range(at..at + c.len_utf8(), "");
        }
    }
    s
}

#[test]
fn fuzz_trusted_html() {
    let n: usize = std::env::var("HERMET_TRUSTED_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30_000);
    let out_path = std::env::var("HERMET_TRUSTED_OUT").ok();
    let mut out = String::new();
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut accepted = 0;
    for case in 0..n {
        // Three kinds: random concatenation of fragments, built by the rules, built and then broken
        let mut html = String::new();
        match case % 3 {
            0 => {
                for _ in 0..1 + rng.next() % 12 {
                    html.push_str(rng.pick(FRAGMENTS));
                }
            }
            1 => gen_flow(&mut rng, 0, &mut html),
            _ => {
                let mut base = String::new();
                gen_flow(&mut rng, 0, &mut base);
                html = mutate(&mut rng, &base);
            }
        }
        let t = std::time::Instant::now();
        let result = check_trusted_html(&html);
        assert!(
            t.elapsed().as_millis() < 100,
            "check took too long: {html:?}"
        );
        let t_val = std::time::Instant::now();
        let validated = validate_trusted_html(&html);
        assert!(
            t_val.elapsed().as_millis() < 100,
            "validate took too long: {html:?}"
        );
        assert_eq!(
            validated.as_ref(),
            result.as_ref().map(|_| &()),
            "validate_trusted_html disagreed with check_trusted_html on case {case}: {html:?}"
        );
        if let Ok(skeleton) = result {
            accepted += 1;
            let sk: Vec<String> = skeleton.iter().map(|s| json_str(s)).collect();
            out.push_str(&format!(
                "{{\"case\":{case},\"html\":{},\"skeleton\":[{}]}}\n",
                json_str(&html),
                sk.join(",")
            ));
        }
    }
    eprintln!("trusted: {n} cases, accepted {accepted}");
    assert!(
        accepted > 50,
        "too few inputs were accepted for this to be a meaningful test ({accepted})"
    );
    if let Some(path) = out_path {
        std::fs::write(path, out).expect("cannot write the output file");
    }
}
