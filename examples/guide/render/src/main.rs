//! Static generation program for the guide sample (examples/guide) (plan 5.8, 6.1). Static generation (`hermet build`)
//! reads `[package.metadata.hermet.prerender] native = "hermet-guide-render"` in the parent Cargo.toml and runs
//! `cargo run --locked -p hermet-guide-render -- <temp dir>`. It runs on the local machine (natively) at build time and is
//! not part of the production Worker Wasm. No Node.js (same approach as site-render in learn-workers-rs, 2026-11-22).
//!
//! 1. Build the list of pages from the Markdown body files (`../content/guide/**/*.md`). The URL is `/<path without .md>/`
//! 2. Call fhl (a Markdown-to-HTML CLI that also highlights code) once to convert all the Markdown
//! 3. Fit each body to the allowlist of trusted HTML: relative links between Markdown files become the served URLs
//!    (links to pages not copied into the sample, other chapters of learn-workers-rs, are unlinked, keeping only the
//!    text). Each `id` gets the `c-` prefix, and so does each link to one of those ids, on this page or on another
//!    page of the guide; a link to anything else stays as written (`hermet::collect_content_ids` for every page, then
//!    `hermet::rewrite_content_anchors`). What only fhl writes is this program's (`for_allowlist`): `data-lang` is
//!    dropped, `<pre>` gets `tabindex="0"` so keyboard users can scroll wide code blocks, and the two numeric character
//!    references fhl writes in footnotes become the characters
//! 4. Render the template for each page and for the index page (`/`) with the title and the body as its values
//!    (`hermet::write_prerendered`: Hermet's head and CSP, and the canonical URL when the mode declares a public origin).
//!    The body goes in as checked HTML (`hermet::built_html`: the allowlist that HTML read from D1 passes); every body
//!    is checked before the first page is written, and the error names every page that does not pass (`checked`). Write
//!    `sitemap.xml` with the same URLs (`hermet::write_sitemap`; it writes nothing when the mode declares no public
//!    origin, as mode default does)
//! 5. Add the icon and manifest links and the Service Worker registration (`pwa/sw-register.js`) to each page's head,
//!    and fix that page's CSP (`_headers`) (Hermet adds the icon and manifest parts from the declaration in Cargo.toml). Place `/sw.js`.
//!    The icons and the manifest are files of the site's `public/` (`../public/`): Hermet serves them under their own names
//!
//! Static generation then checks the finished HTML and `_headers` and applies them to `.hermet/public` (if a check fails, no
//! page is applied).
//!
//! The body is 3 pages copied from `guide/part3-handlers/` of learn-workers-rs (the workers-rs guide) (2026-11-22,
//! commit 3c4b2f0), and one page written for this sample (`guide/sample/footnotes.md`: footnotes, as fhl 0.8.0 writes them). The icons and manifest were copied from `site/tools/pwa/` in the same repository.
//! Environment variable: `FHL` (the fhl executable; default: fhl on PATH)

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use hermet_syntax::{base64, sha256};

const SW_REGISTER: &str = include_str!("../pwa/sw-register.js");
const SW_SOURCE: &str = include_str!("../pwa/sw.js");
/// Icon and manifest links. The manifest uses crossorigin="use-credentials" (it sits behind Cloudflare Access and must be fetched with cookies)
const PWA_HEAD: &str = concat!(
    "<link rel=\"icon\" href=\"/favicon.svg\" type=\"image/svg+xml\"><link rel=\"apple-touch-icon\" href=\"/icons/apple-touch-icon.png\">\n",
    "<link rel=\"manifest\" href=\"/manifest.webmanifest\" crossorigin=\"use-credentials\">\n",
);
/// Where the Markdown body files live (paths under it become the URLs as is)
const CONTENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../content");

struct GuideFrame {
    /// Text: the template escapes it
    title: String,
    /// The converted body, checked against the allowlist of trusted HTML (`hermet::built_html`)
    body: hermet::TrustedHtml,
    /// Template marker. CI uses this string to check that this template is not in the production Wasm
    build: &'static str,
}
hermet::template!(GuideFrame, "pages/guide.html");

fn main() -> ExitCode {
    let Some(out) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: hermet-guide-render <output directory> (passed by static generation in hermet build)");
        return ExitCode::from(2);
    };
    match run(&out, Path::new(CONTENT)) {
        Ok(report) => {
            println!("hermet-guide-render: {report}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("hermet-guide-render: {why}");
            ExitCode::FAILURE
        }
    }
}

fn run(out: &Path, content: &Path) -> Result<String, String> {
    // A </ inside <script> can close the element there (and the CSP hash would no longer match)
    if SW_REGISTER.contains("</") {
        return Err("pwa/sw-register.js contains </ (it cannot go into an inline script)".into());
    }
    // Static generation passes the mode's base path (Config::base_path). Without one, the site is at the root of its host
    let base = std::env::var("HERMET_BASE_PATH").unwrap_or_default();
    let mds = list_md(content)?;
    if mds.is_empty() {
        return Err(format!("no Markdown in {}", content.display()));
    }
    let urls: Vec<String> = std::iter::once("/".to_string())
        .chain(mds.iter().map(|m| url_of(m)))
        .collect();

    let converted = with_fhl_work(out, |work| convert(content, work))?;

    // Pages: the title and the body are the template's values
    let mut built = BTreeMap::new();
    let mut unlinked = 0;
    // Links first, for every page: the ids of all the pages are known before any link to one is rewritten
    let mut linked = Vec::new();
    for md in &mds {
        let (body, n) = rewrite_links(&converted[md].1, md, &mds)
            .map_err(|why| format!("{}: {why}", url_of(md)))?;
        unlinked += n;
        linked.push(body);
    }
    let ids: BTreeMap<String, BTreeSet<String>> = mds
        .iter()
        .zip(&linked)
        .map(|(md, body)| (url_of(md), hermet::collect_content_ids(body)))
        .collect();
    let mut pages = Vec::new();
    for (md, body) in mds.iter().zip(&linked) {
        // The ids and the links to them (Hermet's), then what only fhl writes (this program's)
        let anchored = hermet::rewrite_content_anchors(body, &url_of(md), &ids)?;
        pages.push((
            url_of(md),
            unescape(&converted[md].0),
            for_allowlist(&anchored),
        ));
    }
    // Index page (/): each page's title and link
    let list: String = mds
        .iter()
        .map(|md| {
            format!(
                "<li><a href=\"{}\">{}</a></li>",
                url_of(md),
                converted[md].0
            )
        })
        .collect();
    let index = format!("<h1>workers-rs guide (Hermet sample)</h1>\n<p>{} pages: those under part3-handlers are copied from the learn-workers-rs guide.</p>\n<ul>{list}</ul>\n", mds.len());
    pages.push((
        "/".to_string(),
        "workers-rs guide (Hermet sample)".to_string(),
        index,
    ));
    // Every body is checked before the first page is written, so one build names every page that does not pass
    for (url, title, body) in checked(pages)? {
        let frame = GuideFrame {
            title,
            body,
            build: "hermet-guide",
        };
        hermet::write_prerendered(out, hermet::generated!(), &url, &frame)?;
        built.insert(url.clone(), pwa_head(out, &url, &base)?);
    }
    // Static generation passes the mode's public origin (HERMET_PUBLIC_ORIGIN). Without one, this writes nothing
    hermet::write_sitemap(
        out,
        hermet::generated!(),
        &urls.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;

    let version = write_sw(out, &built, &base)?;
    fix_headers(out, &built, &base)?;
    Ok(format!("wrote {} pages (including the index) and placed /sw.js (version {version}); unlinked {unlinked} links to pages not copied", built.len()))
}

/// Check the body of every page (url, title, body) against the allowlist of trusted HTML (`hermet::built_html`), all of
/// them before any is given up: the error names each page that does not pass, with what the check refused first in
/// it, and how many of the pages they are. Stopping at the first page would show one page a build.
fn checked(
    pages: Vec<(String, String, String)>,
) -> Result<Vec<(String, String, hermet::TrustedHtml)>, String> {
    let total = pages.len();
    let mut passed = Vec::new();
    let mut refused = Vec::new();
    for (url, title, body) in pages {
        match hermet::built_html(body) {
            Ok(body) => passed.push((url, title, body)),
            Err(why) => refused.push(format!("  {url}: {why}")),
        }
    }
    if refused.is_empty() {
        return Ok(passed);
    }
    Err(format!(
        "{} of {total} pages do not pass the trusted HTML check:\n{}",
        refused.len(),
        refused.join("\n")
    ))
}

/// The Markdown files under `content` (relative paths with `/` separators, sorted)
fn list_md(content: &Path) -> Result<Vec<String>, String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                walk(base, &path, out)?;
            } else if path.extension().is_some_and(|x| x == "md") {
                out.push(
                    path.strip_prefix(base)
                        .map_err(|e| e.to_string())?
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(content, content, &mut out)?;
    out.sort();
    Ok(out)
}

/// Static generation gives us the public folder inside this build's staging directory.
/// Keep intermediate files beside it and remove only the directory we created.
fn with_fhl_work<T>(
    out: &Path,
    convert: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let staging = out.parent().ok_or("the output directory has no parent")?;
    // When invoked directly, the parent may not exist yet.
    fs::create_dir_all(staging).map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let work = staging.join("fhl-work");
    fs::create_dir(&work).map_err(|e| format!("cannot create {}: {e}", work.display()))?;
    let result = convert(&work);
    match (result, fs::remove_dir_all(&work)) {
        (result, Ok(())) => result,
        (Ok(_), Err(e)) => Err(format!("cannot remove {}: {e}", work.display())),
        (Err(why), Err(e)) => Err(format!("{why}\ncannot remove {}: {e}", work.display())),
    }
}

/// Convert all the Markdown with fhl. Returns (title, body) per Markdown file; both are HTML already escaped by fhl
fn convert(content: &Path, tmp: &Path) -> Result<BTreeMap<String, (String, String)>, String> {
    let fhl = std::env::var("FHL").unwrap_or_else(|_| "fhl".into());
    let html_dir = tmp.join("fhl");
    let status = Command::new(&fhl)
        .args([
            "--static-site",
            "--html-lang",
            "en",
            "--raw-html",
            "unsafe",
            "--force",
            "-q",
            "-o",
        ])
        .arg(format!("{}/", html_dir.display()))
        .arg(content)
        .status()
        .map_err(|e| format!("cannot start fhl ({fhl}): {e}"))?;
    if !status.success() {
        return Err(format!("fhl failed ({status})"));
    }
    let mut out = BTreeMap::new();
    for md in list_md(content)? {
        let file = html_dir.join(format!("{}.html", md.trim_end_matches(".md")));
        let page = fs::read_to_string(&file)
            .map_err(|e| format!("cannot read the converted output of {md}: {e}"))?;
        let title = between(&page, "<title>", "</title>")
            .ok_or_else(|| format!("{md}: the fhl page has no <title>"))?
            .to_string();
        let body = body_of(&page)
            .ok_or_else(|| {
                format!(
                    "{md}: the fhl page is not in the expected shape (no <link> to highlight.css)"
                )
            })?
            .to_string();
        out.insert(md, (title, body));
    }
    Ok(out)
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    Some(&text[start..start + text[start..].find(close)?])
}

/// Cut the body out of an fhl `--static-site` page: from the line after the highlight.css `<link>` to the end (fhl writes no `<body>`)
fn body_of(page: &str) -> Option<&str> {
    let head = "<link rel=\"stylesheet\" href=\"";
    let mut from = 0;
    while let Some(i) = page[from..].find(head) {
        let start = from + i;
        let line_end = page[start..].find('\n')? + start;
        if let Some(path) = page[start + head.len()..line_end].strip_suffix("\">") {
            if path.ends_with("highlight.css") && !path.contains('"') {
                return Some(&page[line_end + 1..]);
            }
        }
        from = line_end;
    }
    None
}

/// Fix relative links. A link between Markdown files becomes the served URL if the target page was copied; otherwise it is
/// unlinked, keeping only the text (returns the fixed body and the number unlinked). Links with a scheme, or starting with `/` or `#`,
/// stay as they are. A relative link to anything other than Markdown is an error
fn rewrite_links(body: &str, md: &str, mds: &[String]) -> Result<(String, usize), String> {
    let open = "<a href=\"";
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    let mut unlinked = 0;
    while let Some(i) = rest.find(open) {
        let start = i + open.len();
        let end = rest[start..].find('"').ok_or("unclosed <a href>")? + start;
        let href = &rest[start..end];
        if has_scheme(href) || href.starts_with('/') || href.starts_with('#') {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let raw = href.replace("&amp;", "&");
        let (target, hash) = raw
            .find('#')
            .map_or((raw.as_str(), ""), |h| (&raw[..h], &raw[h..]));
        let target = target.split('?').next().unwrap_or("");
        let file = resolve(md, &percent_decode(target))
            .ok_or_else(|| format!("cannot resolve relative link {href}"))?;
        // fhl rewrites links to converted Markdown as .html (the .html in the same place). Treat both as the original .md
        let file = match file.strip_suffix(".html") {
            Some(stem) => format!("{stem}.md"),
            None if file.ends_with(".md") => file,
            None => {
                return Err(format!(
                    "relative link to something other than Markdown: {href}"
                ))
            }
        };
        if mds.contains(&file) {
            out.push_str(&rest[..start]);
            out.push_str(&format!("{}{hash}", url_of(&file)).replace('&', "&amp;"));
            rest = &rest[end..];
        } else {
            // Page not copied: turn <a ...>text</a> into just the text (fhl's <a> elements are never nested)
            let close = rest[end..].find("</a>").ok_or("unclosed <a>")? + end;
            let text_start = rest[end..close].find('>').ok_or("unclosed <a>")? + end + 1;
            out.push_str(&rest[..i]);
            out.push_str(&rest[text_start..close]);
            rest = &rest[close + "</a>".len()..];
            unlinked += 1;
        }
    }
    out.push_str(rest);
    Ok((out, unlinked))
}

fn has_scheme(href: &str) -> bool {
    let Some(colon) = href.find(':') else {
        return false;
    };
    let scheme = &href[..colon];
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

/// Resolve `rel` against the folder of `from` (a Markdown path relative to content). None if it leaves content
fn resolve(from: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("two hex digits"));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The site's URL rule: `guide/a/b.md` -> `/guide/a/b/`
fn url_of(md: &str) -> String {
    format!("/{}/", md.trim_end_matches(".md"))
}

/// What only fhl writes, fitted to the allowlist of trusted HTML, after Hermet has put the `c-` prefix on the ids and on
/// the links to them (`hermet::rewrite_content_anchors`). `hermet::built_html` then checks the result; it changes nothing.
///
/// - `data-lang` on `<pre>` is dropped: the allowlist has no `data-*` attribute, and the language is in the class of the
///   `<code>` inside (`language-rust`)
/// - `<pre>` gets `tabindex="0"` when absent so keyboard users can focus and scroll overflowing code blocks
/// - The numeric character references fhl writes in footnotes ([`FOOTNOTE_REFERENCES`]) become what the allowlist takes
///
/// fhl writes `<`, `>` and `"` in text and in attribute values as character references, so a `<` starts a tag and the next
/// `>` ends it.
fn for_allowlist(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(open) = rest.find("<pre") {
        let after = rest.as_bytes().get(open + 4).copied();
        if !matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
            out.push_str(&rest[..open + 4]);
            rest = &rest[open + 4..];
            continue;
        }
        let close = rest[open..].find('>').map_or(rest.len(), |c| open + c + 1);
        out.push_str(&rest[..open]);
        let mut tag = rest[open..close].to_string();
        if let Some(at) = tag.find(" data-lang=\"") {
            let end = tag[at + 12..]
                .find('"')
                .map_or(tag.len(), |e| at + 12 + e + 1);
            tag.replace_range(at..end, "");
        }
        if tag.ends_with('>') && !tag.contains(" tabindex=") {
            tag.insert_str(tag.len() - 1, " tabindex=\"0\"");
        }
        out.push_str(&tag);
        rest = &rest[close..];
    }
    out.push_str(rest);
    FOOTNOTE_REFERENCES
        .iter()
        .fold(out, |html, (reference, written)| {
            html.replace(reference, written)
        })
}

/// The numeric character references fhl 0.8.0 writes in a footnote (before and inside the link back to the text), and
/// what the body holds instead. The allowlist of trusted HTML takes a short list of character references, and these
/// are not in it: a no-break space has a name that is, and the arrow is written as the characters themselves (the
/// arrow, and the selector that keeps it text and not an emoji).
const FOOTNOTE_REFERENCES: &[(&str, &str)] = &[
    ("&#160;", "&nbsp;"),
    ("&#x21a9;&#xfe0e;", "\u{21a9}\u{fe0e}"),
];

/// The text of a title fhl wrote as HTML (the template escapes the value it is given)
fn unescape(html: &str) -> String {
    html.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#34;", "\"")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The text with the site's base path (`/blog`) before every path of the site in quotes. This program adds the head parts of the
/// PWA itself, after Hermet has written the page, so it adds the base path to them too
fn under(text: &str, base: &str) -> String {
    text.replace("\"/", &format!("\"{base}/"))
}

/// Add the icon and manifest links and the Service Worker registration to the head of a page Hermet has written.
/// Returns the finished HTML
fn pwa_head(out: &Path, url: &str, base: &str) -> Result<String, String> {
    let file = out.join(&url[1..]).join("index.html");
    let frame =
        fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let n = frame.matches("</head>").count();
    if n != 1 {
        return Err(format!("{url}: the page has {n} of </head> (expected 1)"));
    }
    let html = frame.replacen(
        "</head>",
        &format!(
            "{}<script>{}</script>\n</head>",
            under(PWA_HEAD, base),
            under(SW_REGISTER, base)
        ),
        1,
    );
    fs::write(&file, &html).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    Ok(html)
}

/// `/sw.js`: the version is derived from the generated pages and sw.js (when a page changes, /sw.js changes, and the browser fetches the update)
fn write_sw(out: &Path, built: &BTreeMap<String, String>, base: &str) -> Result<String, String> {
    let mut seed = SW_SOURCE.to_string();
    for (url, html) in built {
        seed.push_str(&format!("\n{url}\n{html}"));
    }
    let version = hex(&sha256(seed.as_bytes()))[..16].to_string();
    let pages = format!(
        "[{}]",
        built
            .keys()
            .map(|u| format!("\"{base}{u}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    for mark in ["__HERMET_GUIDE_SW_VERSION__", "__HERMET_GUIDE_SW_PAGES__"] {
        if SW_SOURCE.matches(mark).count() != 1 {
            return Err(format!("pwa/sw.js does not have exactly one {mark}"));
        }
    }
    let sw = SW_SOURCE
        .replacen("__HERMET_GUIDE_SW_VERSION__", &version, 1)
        .replacen("__HERMET_GUIDE_SW_PAGES__", &pages, 1);
    fs::write(out.join("sw.js"), sw).map_err(|e| format!("cannot write sw.js: {e}"))?;
    Ok(version)
}

/// `_headers`: fix the CSP of the generated pages (the registration script's hash, `worker-src 'self'`, the Trusted Types policy
/// `hermet-sw`) and add the `/sw.js` rule. Hermet adds `img-src 'self'` for the icons and `manifest-src 'self'` for the manifest
/// (`[package.metadata.hermet] images` and `manifest` in render/Cargo.toml; since 2026-11-22. Before that, they were added here)
fn fix_headers(out: &Path, built: &BTreeMap<String, String>, base: &str) -> Result<(), String> {
    let script_hash = format!(
        "'sha256-{}'",
        base64(&sha256(under(SW_REGISTER, base).as_bytes()))
    );
    let file = out.join("_headers");
    let text = fs::read_to_string(&file).map_err(|e| format!("cannot read _headers: {e}"))?;
    let mut rule = "";
    let mut changed = 0;
    let mut lines = Vec::new();
    for line in text.split('\n') {
        if !line.is_empty() && !line.starts_with(char::is_whitespace) {
            // A rule names the URL a browser asks for, which has the base path
            rule = line.trim().strip_prefix(base).unwrap_or_default();
        }
        let trimmed = line.trim_start();
        let is_csp =
            trimmed.len() > 24 && trimmed[..24].eq_ignore_ascii_case("content-security-policy:");
        if is_csp && built.contains_key(rule) {
            changed += 1;
            let indent = &line[..line.len() - trimmed.len()];
            let value = trimmed[24..].trim_start();
            let gap = &trimmed[24..trimmed.len() - value.len()];
            lines.push(format!(
                "{indent}{}{gap}{}",
                &trimmed[..24],
                page_csp(value, &script_hash)
            ));
        } else {
            lines.push(line.to_string());
        }
    }
    if changed != built.len() {
        return Err(format!(
            "fixed the _headers CSP for {changed} pages (expected {})",
            built.len()
        ));
    }
    let mut joined = lines.join("\n");
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined.push_str(base);
    joined.push_str("/sw.js\n  Cache-Control: no-cache\n  X-Content-Type-Options: nosniff\n  Content-Security-Policy: default-src 'none'; connect-src 'self'\n");
    fs::write(&file, joined).map_err(|e| format!("cannot write _headers: {e}"))
}

fn page_csp(csp: &str, script_hash: &str) -> String {
    let mut parts: Vec<String> = csp
        .split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            let mut words = d.split_whitespace();
            match words.next() {
                Some("script-src") => {
                    let mut v: Vec<&str> = vec!["script-src"];
                    v.extend(words.filter(|w| *w != "'none'" && *w != script_hash));
                    v.push(script_hash);
                    v.join(" ")
                }
                Some("trusted-types") => "trusted-types hermet-sw".to_string(),
                Some(name @ "worker-src") => {
                    let mut v: Vec<&str> = vec![name];
                    v.extend(words.filter(|w| *w != "'none'" && *w != "'self'"));
                    v.push("'self'");
                    v.join(" ")
                }
                _ => d.to_string(),
            }
        })
        .collect();
    for directive in ["worker-src"] {
        if !parts
            .iter()
            .any(|d| d.split_whitespace().next() == Some(directive))
        {
            parts.push(format!("{directive} 'self'"));
        }
    }
    parts.join("; ")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts this program adds itself are under the base path, as the page and the rules Hermet writes are
    #[test]
    fn the_pwa_is_under_the_base_path() {
        for base in ["", "/blog"] {
            let out = std::env::temp_dir().join(format!(
                "hermet-guide-base{}-{}",
                base.replace('/', "-"),
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&out);
            fs::create_dir_all(out.join("a")).unwrap();
            fs::write(out.join("a/index.html"), "<html><head></head></html>").unwrap();
            let rule = format!(
                "{base}/a/\n  Content-Security-Policy: script-src 'none'; trusted-types 'none'\n"
            );
            fs::write(out.join("_headers"), rule).unwrap();
            let page = pwa_head(&out, "/a/", base).unwrap();
            let built = BTreeMap::from([("/a/".to_string(), page.clone())]);
            write_sw(&out, &built, base).unwrap();
            fix_headers(&out, &built, base).unwrap();
            for part in [
                format!("href=\"{base}/icons/apple-touch-icon.png\""),
                format!("href=\"{base}/manifest.webmanifest\""),
                format!("createScriptURL(\"{base}/sw.js\")"),
                format!("{{ scope: \"{base}/\" }}"),
            ] {
                assert!(page.contains(&part), "{part}: {page}");
            }
            let read = |name: &str| fs::read_to_string(out.join(name)).unwrap();
            assert!(read("sw.js").contains(&format!("const PAGES = [\"{base}/a/\"];")));
            let script = page
                .split("<script>")
                .nth(1)
                .unwrap()
                .split("</script>")
                .next()
                .unwrap();
            let headers = read("_headers");
            assert!(
                headers.contains(&base64(&sha256(script.as_bytes())))
                    && headers.contains(&format!("\n{base}/sw.js\n")),
                "{headers}"
            );
            let _ = fs::remove_dir_all(&out);
        }
    }

    #[test]
    fn conversion_uses_only_its_own_staging_directory() {
        let staging = Path::new(env!("OUT_DIR")).join(format!("guide-test-{}", std::process::id()));
        fs::create_dir(&staging).unwrap();
        let out = staging.join("public");
        fs::create_dir(&out).unwrap();
        let work = staging.join("fhl-work");
        fs::create_dir(&work).unwrap();
        let kept = work.join("keep");
        fs::write(&kept, "existing").unwrap();
        let result: Result<(), String> =
            with_fhl_work(&out, |_| panic!("must not reuse an existing directory"));
        assert!(result.unwrap_err().contains("fhl-work"));
        assert_eq!(fs::read_to_string(&kept).unwrap(), "existing");
        fs::remove_file(kept).unwrap();
        fs::remove_dir(&work).unwrap();

        for result in [Ok(()), Err("conversion failed".to_string())] {
            let actual = with_fhl_work(&out, |dir| {
                assert_eq!(dir, work);
                fs::write(dir.join("partial.html"), "page").unwrap();
                result.clone()
            });
            assert_eq!(actual, result);
            assert!(!work.exists());
        }
        fs::remove_dir(out).unwrap();
        fs::remove_dir(staging).unwrap();
    }

    fn mds() -> Vec<String> {
        ["guide/p/a.md", "guide/p/b.md"].map(String::from).to_vec()
    }

    #[test]
    fn links_to_copied_pages_become_urls_and_others_become_text() {
        let body = concat!(
            "<p><a href=\"b.html#x\">B</a> <a href=\"../q/c.md\"><code>C</code></a> <a href=\"https://e.example/\">E</a> ",
            "<a href=\"#top\">T</a> <a href=\"../../README.md\">R</a></p>"
        );
        let (out, n) = rewrite_links(body, "guide/p/a.md", &mds()).unwrap();
        assert_eq!(out, "<p><a href=\"/guide/p/b/#x\">B</a> <code>C</code> <a href=\"https://e.example/\">E</a> <a href=\"#top\">T</a> R</p>");
        assert_eq!(n, 2);
        // A relative link to non-Markdown, and a link outside content, are errors
        assert!(rewrite_links("<a href=\"img.png\">i</a>", "guide/p/a.md", &mds()).is_err());
        assert!(rewrite_links("<a href=\"../../../x.md\">x</a>", "guide/p/a.md", &mds()).is_err());
    }

    /// As `main` fits a body: Hermet's part, then this program's
    fn fit(body: &str, url: &str, ids: &BTreeMap<String, BTreeSet<String>>) -> String {
        for_allowlist(&hermet::rewrite_content_anchors(body, url, ids).unwrap())
    }

    #[test]
    fn a_body_is_fitted_to_the_allowlist() {
        let body = concat!(
            "<h1 id=\"見出し-一\">見出し 一</h1>\n",
            "<p><a href=\"#%E8%A6%8B%E5%87%BA%E3%81%97-%E4%B8%80\">上へ</a> <a href=\"/guide/p/b/#x\">B</a> <a href=\"/guide/p/b/#%E7%AF%80\">B2</a> ",
            "<a href=\"/guide/p/b/#gone\">B3</a> <a href=\"/about#team\">A</a> <a href=\"/about#x\">A2</a> <a href=\"https://e.example/#x\">E</a> a &lt; b ",
            "<a href=\"/guide/p/b/?view=compact&amp;n=1#x\">Q</a> <a href=\"/about?p=/guide/p/b/#x\">Q2</a></p>\n",
            "<pre class=\"highlight\" data-lang=\"rust\"><code class=\"language-rust\"><span class=\"s\">&#34;id=&#34;</span></code></pre>\n"
        );
        let other = "<h2 id=\"x\">X</h2><h2 id=\"節\">節</h2>";
        let ids: BTreeMap<String, BTreeSet<String>> = [
            ("/guide/p/a/".to_string(), hermet::collect_content_ids(body)),
            (
                "/guide/p/b/".to_string(),
                hermet::collect_content_ids(other),
            ),
        ]
        .into();
        assert_eq!(ids["/guide/p/b/"], ["x", "節"].map(String::from).into());
        let fitted = fit(body, "/guide/p/a/", &ids);
        // The prefix goes on the ids, and on the links to them alone: a heading of this page and of another page of the
        // guide. A fragment that page does not have, a page that is not the guide's (/about, even with a fragment that is
        // an id elsewhere) and another site stay as written
        assert_eq!(
            fitted,
            concat!(
                "<h1 id=\"c-見出し-一\">見出し 一</h1>\n",
                "<p><a href=\"#c-見出し-一\">上へ</a> <a href=\"/guide/p/b/#c-x\">B</a> <a href=\"/guide/p/b/#c-%E7%AF%80\">B2</a> ",
                "<a href=\"/guide/p/b/#gone\">B3</a> <a href=\"/about#team\">A</a> <a href=\"/about#x\">A2</a> <a href=\"https://e.example/#x\">E</a> a &lt; b ",
                // A query is kept and is not part of the page's name
                "<a href=\"/guide/p/b/?view=compact&amp;n=1#c-x\">Q</a> <a href=\"/about?p=/guide/p/b/#x\">Q2</a></p>\n",
                "<pre class=\"highlight\" tabindex=\"0\"><code class=\"language-rust\"><span class=\"s\">&#34;id=&#34;</span></code></pre>\n"
            )
        );
        // What fhl wrote does not pass as it is; fitted, it does
        assert!(hermet::built_html(body).is_err());
        assert_eq!(hermet::built_html(fitted.clone()).unwrap().as_str(), fitted);
        // Idempotent when tabindex="0" is already present, and bare <pre> tags get tabindex="0" too
        assert_eq!(for_allowlist(&fitted), fitted);
        let bare = for_allowlist("<pre><code>plain</code></pre>");
        assert_eq!(bare, "<pre tabindex=\"0\"><code>plain</code></pre>");
        assert_eq!(hermet::built_html(bare.clone()).unwrap().as_str(), bare);
        // Footnotes as fhl 0.8.0 writes them: the ids and both links get the prefix, role stays, and the two numeric
        // character references become what the allowlist takes
        let notes = concat!(
            "<p>Text<sup id=\"fnref:1\"><a href=\"#fn:1\" class=\"footnote-ref\" role=\"doc-noteref\">1</a></sup>.</p>\n",
            "<div class=\"footnotes\" role=\"doc-endnotes\">\n<hr>\n<ol>\n<li id=\"fn:1\">\n",
            "<p>Note.&#160;<a href=\"#fnref:1\" class=\"footnote-backref\" role=\"doc-backlink\">&#x21a9;&#xfe0e;</a></p>\n</li>\n</ol>\n</div>\n"
        );
        let ids: BTreeMap<String, BTreeSet<String>> =
            [("/n/".to_string(), hermet::collect_content_ids(notes))].into();
        let fitted_notes = fit(notes, "/n/", &ids);
        assert_eq!(
            fitted_notes,
            concat!(
                "<p>Text<sup id=\"c-fnref:1\"><a href=\"#c-fn:1\" class=\"footnote-ref\" role=\"doc-noteref\">1</a></sup>.</p>\n",
                "<div class=\"footnotes\" role=\"doc-endnotes\">\n<hr>\n<ol>\n<li id=\"c-fn:1\">\n",
                "<p>Note.&nbsp;<a href=\"#c-fnref:1\" class=\"footnote-backref\" role=\"doc-backlink\">\u{21a9}\u{fe0e}</a></p>\n</li>\n</ol>\n</div>\n"
            )
        );
        assert!(hermet::built_html(notes).is_err());
        hermet::built_html(fitted_notes).unwrap();
        // A link to an id this page does not have is left as written, and the check refuses it
        let dangling = fit("<p><a href=\"#top\">T</a></p>", "/guide/p/a/", &ids);
        assert_eq!(dangling, "<p><a href=\"#top\">T</a></p>");
        assert!(hermet::built_html(dangling).unwrap_err().contains("#top"));
        // What is outside the list stays refused: built_html changes nothing
        let why = hermet::built_html("<p onclick=\"x\">a</p>").unwrap_err();
        assert!(why.contains("onclick"), "{why}");
        assert_eq!(
            unescape("A &amp; B &lt;T&gt; &#34;q&#34;"),
            "A & B <T> \"q\""
        );
    }

    #[test]
    fn every_page_that_does_not_pass_is_named_at_once() {
        let page = |url: &str, body: &str| (url.to_string(), "T".to_string(), body.to_string());
        let ok = checked(vec![page("/a/", "<p>a</p>"), page("/b/", "<p>b</p>")]).unwrap();
        assert_eq!(
            ok.iter()
                .map(|(url, _, body)| (url.as_str(), body.as_str()))
                .collect::<Vec<_>>(),
            [("/a/", "<p>a</p>"), ("/b/", "<p>b</p>")]
        );
        // Two of three do not pass: both are named, each with what was refused first in it
        let why = checked(vec![
            page("/a/", "<h2 id=\"x\">a</h2>"),
            page("/b/", "<p>b</p>"),
            page("/c/", "<p><input></p>"),
        ])
        .unwrap_err();
        let lines: Vec<&str> = why.lines().collect();
        assert_eq!(lines[0], "2 of 3 pages do not pass the trusted HTML check:");
        assert!(
            lines.len() == 3
                && lines[1].starts_with("  /a/: built_html: ")
                && lines[1].contains("id must start with c-"),
            "{why}"
        );
        assert!(
            lines[2].starts_with("  /c/: built_html: ")
                && lines[2].contains("<input> is not allowed"),
            "{why}"
        );
    }

    #[test]
    fn page_csp_adds_what_the_page_needs_once() {
        let csp = page_csp("default-src 'none'; script-src 'none'; trusted-types hermet; img-src 'self'; manifest-src 'self'", "'sha256-X'");
        assert_eq!(csp, "default-src 'none'; script-src 'sha256-X'; trusted-types hermet-sw; img-src 'self'; manifest-src 'self'; worker-src 'self'");
        // Applying it twice gives the same result
        assert_eq!(page_csp(&csp, "'sha256-X'"), csp);
    }

    #[test]
    fn body_starts_after_the_highlight_css_line() {
        let page =
            "<title>T</title>\n<link rel=\"stylesheet\" href=\"../highlight.css\">\n<h1>T</h1>\n";
        assert_eq!(body_of(page), Some("<h1>T</h1>\n"));
        assert_eq!(between(page, "<title>", "</title>"), Some("T"));
    }
}
