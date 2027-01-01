//! V11: checks template parsing and escaping with randomly generated adversarial templates (plan 10.3).
//!
//! 1. Fuzzing: runs each template through the same steps as the macro (comment check -> <script> extraction -> parse) and checks it neither panics nor hangs
//! 2. Material for the browser differential test: renders each accepted template twice, with harmless markers and with dangerous values,
//!    and writes them to `HERMET_V11_OUT`. `tests/v11_browser.mjs` reads them with Chromium's DOMParser and compares them
//!
//! Usage: cargo test -p hermet --test v11_fuzz (add HERMET_V11_OUT=/path/cases.jsonl to also write the material)

use hermet::{escape_attr, escape_text, Url};
use hermet_syntax::{check_comments, extract_scripts, parse_template, Part};

/// A reproducible random number generator (xorshift).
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

/// Template fragments. `{F}` marks an insertion point (replaced with f0, f1, ...).
const FRAGMENTS: &[&str] = &[
    "<p>",
    "</p>",
    "<div>",
    "</div>",
    "<span>",
    "</span>",
    "text ",
    " ",
    "\n",
    "日本語",
    "{F}",
    "{F}{F}",
    "a{F}b",
    "<div class=\"{F}\">",
    "<div class='{F}'>",
    "<div class={F}>",
    "<div class=\"a {F} b\">",
    "<p title=\"{F}\" lang=\"{F}\">",
    "<a href=\"{F}\">",
    "<a href='{F}'>",
    "<a href=\"x{F}\">",
    "<a href=\" {F}\">",
    "<img src=\"{F}\" alt=\"{F}\">",
    "<form action=\"{F}\">",
    "<img srcset=\"{F} 1x, {F} 2x\">",
    "<source srcset='{F}, {F} 2x'>",
    "<base href=\"{F}\">",
    "<meta content=\"{F}\">",
    "<input value=\"{F}\">",
    "<option label=\"{F}\">",
    "<p onclick=\"{F}\">",
    "<p style=\"{F}\">",
    "<p {F}>",
    "<{F}>",
    "</{F}>",
    "<p title=\"x\" {F}=\"y\">",
    "<p data-x=\"{F}\">",
    "<p =\"{F} \">",
    "<p a=\"1\"=\"{F} \">",
    "<p/=\"{F} \">",
    "<p.=\"a {F} \">",
    "<p:a=\"x {F} \">",
    "<title>{F}</title>",
    "<textarea>{F}</textarea>",
    "<xmp>{F}</xmp>",
    "<noscript>{F}</noscript>",
    "<iframe>{F}</iframe>",
    "<noembed>{F}</noembed>",
    "<noframes>{F}</noframes>",
    "<plaintext>",
    // RCDATA elements that only open or only close (mixed with other fragments, they produce shapes where comments and attributes are read differently. Added 2026-11-18)
    "<textarea>",
    "</textarea>",
    "<title>",
    "</title>",
    "<noscript>",
    "</noscript>",
    "<svg><script/>",
    "</script >",
    "<template>",
    "</template>",
    "<script>var a = 1;</script>",
    "<script>{F}</script>",
    "<style>p{}</style>",
    "<style>{F}</style>",
    "<!-- c -->",
    "<!-- {F} -->",
    "<!--",
    "-->",
    "<!---->",
    "<!-->",
    "<template>",
    "</template>",
    "<template shadowrootmode=\"open\">",
    "<svg>",
    "</svg>",
    "<svg><title>{F}</title></svg>",
    "<svg><style>{F}</style></svg>",
    "<math><mi>{F}</mi></math>",
    "<svg><desc>{F}</desc></svg>",
    "<![CDATA[{F}]]>",
    "<table><tr><td>{F}</td></tr></table>",
    "<table>{F}<tr>",
    "<select>{F}<option>{F}</select>",
    "<br/>",
    "<p/>",
    "</",
    "<",
    ">",
    "&",
    "&amp;",
    "&lt;",
    "&#60;",
    "&#x3c;",
    "\"",
    "'",
    "{",
    "}",
    "{{F}}",
    "{ f }",
    "{F-x}",
    "<!DOCTYPE html>",
    "<?xml?>",
    "<ul><li>{F}</ul>",
    "<pre>{F}</pre>",
    "<listing>{F}</listing>",
];

/// A marker. Used to find where in the DOM an inserted value ended up.
fn marker(case: usize, field: usize) -> String {
    format!("ZQ{case}x{field}Z")
}
/// A dangerous value. Markers are added before and after it.
fn danger(case: usize, field: usize) -> String {
    let m = marker(case, field);
    format!("{m}\"'<>&</p></title></textarea></script></style><script>alert(1)</script><!--x--><img src=x onerror=alert(1)>&amp;&lt;{m}E")
}

fn render(parts: &[Part], value: &dyn Fn(usize) -> String) -> String {
    let mut out = String::new();
    let mut field = 0;
    for part in parts {
        match part {
            hermet_syntax::Part::BasePath => {}
            Part::Lit(s) => out.push_str(s),
            Part::Head => out.push_str("<script src=\"/assets/hermet-patch.js\"></script>"),
            Part::PageLang => out.push_str("ja"),
            Part::PageDir => out.push_str("ltr"),
            Part::LangField => {
                out.push_str("<input type=\"hidden\" name=\"hermet-lang\" value=\"ja\">")
            }
            Part::Text(_) => {
                escape_text(&value(field), &mut out);
                field += 1;
            }
            Part::Attr(_) => {
                escape_attr(&value(field), &mut out);
                field += 1;
            }
            // The same escaping as a Url. The dangerous value holds spaces, which SrcsetUrl refuses: here it is only the
            // escaping that is compared, and tests/srcset.rs has the URLs a srcset takes
            Part::Url(_) | Part::SrcsetUrl(_) | Part::Srcset(_) => {
                // The Url type is a same-site path (validated). Url::local also accepts paths that contain dangerous characters
                let url = Url::local(&format!("/{}", value(field))).expect("same-site path");
                url.write_attr_url(&mut out);
                field += 1;
            }
        }
    }
    out
}

fn kinds(parts: &[Part]) -> Vec<&'static str> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Text(_) => Some("text"),
            Part::Attr(_) => Some("attr"),
            Part::Url(_) => Some("url"),
            Part::SrcsetUrl(_) | Part::Srcset(_) => Some("srcset"),
            _ => None,
        })
        .collect()
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[test]
fn fuzz_templates() {
    let n: usize = std::env::var("HERMET_V11_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    let out_path = std::env::var("HERMET_V11_OUT").ok();
    let mut out = String::new();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut accepted, mut rejected) = (0, 0);
    let started = std::time::Instant::now();
    for case in 0..n {
        let len = 1 + (rng.next() % 14) as usize;
        let mut src = String::new();
        let mut f = 0;
        for _ in 0..len {
            let frag = rng.pick(FRAGMENTS);
            let mut piece = String::new();
            for (i, chunk) in frag.split("{F}").enumerate() {
                if i > 0 {
                    piece.push_str(&format!("{{f{f}}}"));
                    f += 1;
                }
                piece.push_str(chunk);
            }
            src.push_str(&piece);
        }
        let t = std::time::Instant::now();
        // Same order as the macro (treated as a file under pages/, so a <script> means rejection)
        let parsed = check_comments(&src).ok().and_then(|_| {
            let (html, scripts) = extract_scripts(&src);
            if !scripts.is_empty() {
                return None;
            }
            parse_template(&html).ok()
        });
        assert!(
            t.elapsed().as_millis() < 200,
            "parsing took too long: {src:?}"
        );
        let Some(parts) = parsed else {
            rejected += 1;
            continue;
        };
        accepted += 1;
        if out_path.is_some() && !kinds(&parts).is_empty() {
            let benign = render(&parts, &|i| marker(case, i));
            let dangerous = render(&parts, &|i| danger(case, i));
            let ks: Vec<String> = kinds(&parts).iter().map(|k| json_str(k)).collect();
            out.push_str(&format!(
                "{{\"case\":{case},\"template\":{},\"benign\":{},\"danger\":{},\"kinds\":[{}]}}\n",
                json_str(&src),
                json_str(&benign),
                json_str(&dangerous),
                ks.join(",")
            ));
        }
    }
    eprintln!(
        "v11: {n} cases, accepted {accepted}, rejected {rejected}, {:?}",
        started.elapsed()
    );
    assert!(
        accepted > n / 10,
        "too few templates were accepted for the test to mean anything ({accepted})"
    );
    if let Some(path) = out_path {
        std::fs::write(&path, out).expect("cannot write the material");
    }
}
