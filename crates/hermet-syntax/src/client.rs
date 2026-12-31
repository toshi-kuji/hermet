//! The rules of a Client Island's `<script>`: the check of its JS, its name, what `for` and `load` may say, the loader
//! that `load` needs, and the import map.
//!
//! They are here, and not in the site's build (`hermet-build`), so that every reader of a `<script>` follows the one
//! set of rules. Nothing of this module is in a Worker: it runs where a site is built.

use std::collections::BTreeMap;

use crate::{asset_name_ok, BuiltModule, Extracted};

/// Whether Client Island JS uses APIs that build HTML from strings (plan chapter 9, D36).
///
/// Elements are built by cloning a server-rendered `<template>`, and values go in through `textContent` or attributes.
/// The core protection is CSP Trusted Types (the browser rejects the assignment itself); this is an early-warning check for browsers
/// that do not support it. It only searches strings, so forms like `el["inner" + "HTML"]` are not found.
/// It also stops when the name appears inside a comment.
pub fn check_script(script: &str) -> Option<String> {
    const SINKS: &[(&str, &str)] = &[
        ("innerHTML", "innerHTML"),
        ("outerHTML", "outerHTML"),
        ("insertAdjacentHTML", "insertAdjacentHTML"),
        ("setHTMLUnsafe", "setHTMLUnsafe"),
        ("parseHTMLUnsafe", "parseHTMLUnsafe"),
        ("createContextualFragment", "createContextualFragment"),
        ("DOMParser", "DOMParser"),
        ("document.write", "document.write"),
        ("srcdoc", "srcdoc"),
        ("eval(", "eval"),
        ("Function(", "Function"),
        ("trustedTypes", "trustedTypes"),
    ];
    // `eval(` and `Function(` are calls of those two names only: not the end of a longer name (`retrieval(`, `isFunction(`).
    // After a `.` they still count (`window.eval(`)
    let hit = |needle: &str| {
        script.match_indices(needle).any(|(at, _)| {
            !needle.ends_with('(')
                || !script[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
        })
    };
    let (_, name) = SINKS.iter().find(|(needle, _)| hit(needle))?;
    Some(format!(
        "{name} is not allowed in a Client Island <script>. Build elements by cloning a server-rendered <template> and set values through textContent or attributes"
    ))
}

/// What is wrong with a Client Island's `<script>`: the code of the diagnostic, and the message.
#[derive(Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
}

impl Problem {
    fn new(code: &'static str, message: impl Into<String>) -> Problem {
        Problem {
            code,
            message: message.into(),
        }
    }
}

/// The `<script>` of one file, read by [`Scripts::read`].
#[derive(Debug, PartialEq, Eq)]
pub struct Script<'a> {
    /// The name its asset URL uses: `/assets/<stem>.<hash>.js`
    pub stem: String,
    /// The JS
    pub body: &'a str,
    /// What it declares about when the JS is loaded (`for`, `load`)
    pub loading: Loading,
}

/// The Client Island `<script>`s of a site, read one file after the other: what a later file cannot take again (the
/// name of the asset, the element names of `for`) is kept here.
pub struct Scripts {
    /// Whether the site has modules (`src/modules/`): a static `import` is then stopped
    has_modules: bool,
    /// The files that have a `<script>`, by the name the asset URL uses
    names: BTreeMap<String, String>,
    /// The element names of `for`, each with the file whose `<script>` names it
    elements: BTreeMap<String, String>,
}

impl Scripts {
    pub fn new(has_modules: bool) -> Scripts {
        Scripts {
            has_modules,
            names: BTreeMap::new(),
            elements: BTreeMap::new(),
        }
    }

    /// The file whose `<script>` is served under `name` (`/assets/<name>.<hash>.js`), if one was read.
    pub fn file_named(&self, name: &str) -> Option<&str> {
        self.names.get(name).map(String::as_str)
    }

    /// The file whose `<script>` names `element` in its `for`, if one was read.
    pub fn file_for(&self, element: &str) -> Option<&str> {
        self.elements.get(element).map(String::as_str)
    }

    /// Reads the `<script>` of one file under `src/components/`. `file` is the file as messages name it, `name` its
    /// file name (`menu.html`), `extracted` what [`crate::extract_scripts_mapped`] took out of it.
    ///
    /// `extracted.attrs` holds the attributes of each of `extracted.scripts`, as the extractor leaves them: a `<script>`
    /// without its list of attributes is a problem (no panic), and the file takes no name by it.
    ///
    /// `Ok(None)` for a file without a `<script>`. The first thing that is wrong is returned, in this order: more than
    /// one `<script>`; what the JS cannot have ([`check_script`]); a static `import`, on a site with modules; the name
    /// of the file, which the asset URL uses; `for` and `load` ([`loading`]); an element another file's `<script>` names.
    pub fn read<'a>(
        &mut self,
        file: &str,
        name: &str,
        extracted: &'a Extracted,
    ) -> Result<Option<Script<'a>>, Problem> {
        let Some((script, attrs)) = self.checked(extracted)? else {
            return Ok(None);
        };
        // The asset URL uses the file name in lowercase (/assets/<name>.<hash>.js), whatever folder under components/ it is in
        let stem = name.trim_end_matches(".html").to_ascii_lowercase();
        if !asset_name_ok(&stem) {
            return Err(Problem::new(
                "html.client_name",
                "the name cannot be used in an asset URL (use only letters, digits, -, and _)",
            ));
        }
        if let Some(first) = self.names.get(&stem) {
            return Err(Problem::new("html.client_name_taken", format!("{first} and {file} both have a <script>, and both would be served as /assets/{stem}.<hash>.js. Rename one of the files")));
        }
        self.names.insert(stem.clone(), file.to_string());
        let loading = self.declared(attrs)?;
        self.elements.extend(
            loading
                .elements
                .iter()
                .map(|e| (e.clone(), file.to_string())),
        );
        Ok(Some(Script {
            stem,
            body: script,
            loading,
        }))
    }

    /// Reads the `<script>` of a file whose JS is on some pages of the site only, beside the JS of the files read with
    /// [`Scripts::read`]: the `layout.html` of a folder of Markdown. The same rules, but for the name: the JS is served
    /// under a name of Hermet's own ([`crate::folder_script_asset`]), so the file takes none.
    ///
    /// An element a `<script>` of the site names cannot be named again: both would be on the folder's pages. Nothing
    /// is kept of what is read here: two folders are on no page together, so each can name the same element.
    pub fn read_beside<'a>(
        &self,
        extracted: &'a Extracted,
    ) -> Result<Option<(&'a str, Loading)>, Problem> {
        let Some((script, attrs)) = self.checked(extracted)? else {
            return Ok(None);
        };
        Ok(Some((script, self.declared(attrs)?)))
    }

    /// The one `<script>` of a file and its attributes, with its JS checked: more than one `<script>`, what the JS
    /// cannot have ([`check_script`]), and a static `import` on a site with modules are problems.
    fn checked<'a>(
        &self,
        extracted: &'a Extracted,
    ) -> Result<Option<(&'a str, &'a [(String, Option<String>)])>, Problem> {
        if extracted.scripts.len() > 1 {
            return Err(Problem::new(
                "html.client_many_scripts",
                "only one <script> is allowed",
            ));
        }
        let Some(script) = extracted.scripts.first() else {
            return Ok(None);
        };
        // The extractor gives each <script> its attributes. An `extracted` changed since (its fields are public) is
        // said as a problem here, before the file takes its name: read again as it was extracted, the file is read
        let Some(attrs) = extracted.attrs.first() else {
            return Err(Problem::new("html.client_load", "the <script> has no list of its attributes: pass what extract_scripts_mapped returned for the file, unchanged"));
        };
        if let Some(problem) = check_script(script) {
            return Err(Problem::new("html.client_script", problem));
        }
        // A static import, on a site that has modules. There it would load a module in Chromium and Firefox and
        // fail in Safari alone, so the build stops it. On a site without modules a static import loads nothing
        // in any browser (the policy has no hash for what it names), as before modules existed: the author
        // sees it at once, and the check, which reads the JS without a parser (crate::js), is not
        // run on sites that do not use what it is for
        if let Some(found) = self
            .has_modules
            .then(|| crate::js::static_imports(script))
            .and_then(|all| all.into_iter().next())
        {
            return Err(Problem::new(
                "html.client_import",
                format!(
                    "line {} of the <script>: {}",
                    found.line,
                    static_import_problem(&found, "a Client Island <script>")
                ),
            ));
        }
        Ok(Some((script, attrs)))
    }

    /// What a `<script>` declares about when its JS loads (Issue #53): for="x-…" load="hover"|"visible"|"media …".
    /// An element is named by one `<script>`: its JS is the one loaded for it.
    fn declared(&self, attrs: &[(String, Option<String>)]) -> Result<Loading, Problem> {
        let loading =
            loading(attrs).map_err(|problem| Problem::new("html.client_load", problem))?;
        if let Some((element, first)) = loading
            .elements
            .iter()
            .find_map(|e| self.elements.get(e).map(|first| (e, first)))
        {
            return Err(Problem::new("html.client_load", format!("for=\"{element}\" is also on the <script> of {first}: one <script> per element name")));
        }
        Ok(loading)
    }
}

/// The import map's text: `{"imports":{"<name>":"<URL>"},"integrity":{"<URL>":"sha256-…"}}`, in the order of the modules.
/// Names and URLs are made of letters, digits, `-`, `_`, `.` and `/` ([`crate::asset_name_ok`]), and the integrity
/// is base64: nothing in it needs escaping, in JSON or inside `<script>`.
///
/// `later` is the Client Island JS that is not loaded with the page: no name (the loader imports it by its URL), only its integrity.
///
/// The URLs of `modules` are as a page names them. Those of `later` are the paths the files are served at, and get
/// `base_path` here, as in [`loader`].
pub fn import_map(modules: &[BuiltModule], later: &[Later], base_path: &str) -> String {
    let imports: Vec<String> = modules
        .iter()
        .map(|m| format!("{:?}:{:?}", m.name, m.path))
        .collect();
    let integrity: Vec<String> = modules
        .iter()
        .map(|m| (m.path.to_string(), m.integrity))
        .chain(
            later
                .iter()
                .map(|l| (format!("{base_path}{}", l.path), l.integrity.as_str())),
        )
        .map(|(path, integrity)| format!("{path:?}:\"sha256-{integrity}\""))
        .collect();
    format!(
        "{{\"imports\":{{{}}},\"integrity\":{{{}}}}}",
        imports.join(","),
        integrity.join(",")
    )
}

/// When a Client Island's JS is loaded, where that is not with the page: the `load` of its `<script>` (Issue #53).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    /// `load="hover"`: when the pointer or the keyboard focus first reaches one of the elements
    Hover,
    /// `load="visible"`: when one of the elements first comes within [`VISIBLE_MARGIN`] of the part of the page on screen
    Visible,
    /// `load="media (max-width: 600px)"`: when the page has one of the elements and the media query matches, at once
    /// or later. On a device the query never matches, the JS is never loaded
    Media(String),
}

impl When {
    /// As written in `load`.
    pub fn written(&self) -> String {
        match self {
            When::Hover => "hover".into(),
            When::Visible => "visible".into(),
            When::Media(query) => format!("media {query}"),
        }
    }
}

/// How far from the part of the page on screen an element of `load="visible"` starts its load: near enough that the
/// file is not fetched for what the visitor never scrolls to, far enough that it is usually there when they arrive.
const VISIBLE_MARGIN: &str = "200px";

/// The JS of one Client Island that is not loaded with the page.
pub struct Later {
    /// The custom elements the JS is for (`for`)
    pub elements: Vec<String>,
    /// When it is loaded (`load`)
    pub when: When,
    /// The path it is served at, without the base path of the site: `/assets/<name>.<hash>.js`
    pub path: String,
    /// The base64 SHA-256 of its body
    pub integrity: String,
    /// The JS
    pub body: String,
}

/// What a Client Island's `<script>` declares about when its JS is loaded (Issue #53).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Loading {
    /// `for="x-menu x-menu-item"`: the custom elements the JS is for. Without `load`, the JS is loaded on the pages that
    /// have one of them, and not on the others
    pub elements: Vec<String>,
    /// `load`: the JS is not loaded with the page, but when this happens to one of the elements
    pub when: Option<When>,
}

/// Reads `for` and `load` from the attributes of a Client Island's `<script>`. The other attributes are left as they
/// were (`type="module"`): the build takes the element out, so none of them reaches a browser.
pub fn loading(attrs: &[(String, Option<String>)]) -> Result<Loading, String> {
    // A browser keeps the first of two attributes with one name and drops the other without a word. Which one was meant is
    // not Hermet's to guess
    if let Some(twice) = ["for", "load"]
        .into_iter()
        .find(|name| attrs.iter().filter(|(n, _)| n == name).count() > 1)
    {
        return Err(format!("the <script> has {twice} more than once: write it once (several elements go in one for, separated by spaces: for=\"x-menu x-menu-item\")"));
    }
    let value = |name: &str| {
        attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_deref().unwrap_or(""))
    };
    let when = match value("load").map(str::trim) {
        None => None,
        Some("hover") => Some(When::Hover),
        Some("visible") => Some(When::Visible),
        Some(other) => match other.strip_prefix("media").filter(|rest| rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_whitespace())) {
            Some(query) => Some(When::Media(media_query(query)?)),
            None => {
                return Err(format!(
                    "load=\"{other}\" is not a way to load a Client Island's JS: write load=\"hover\" (when the pointer or the keyboard focus first reaches the element), load=\"visible\" (when the element comes on screen), load=\"media (max-width: 600px)\" (when the media query matches), or leave load out (with the page)"
                ))
            }
        },
    };
    let elements: Vec<String> = value("for")
        .unwrap_or("")
        .split_ascii_whitespace()
        .map(str::to_string)
        .collect();
    if let Some(bad) = elements.iter().find(|e| !custom_element_name_ok(e)) {
        return Err(format!("for=\"{bad}\" is not a custom element's name: lowercase letters, digits and -, starting with a letter and with at least one - (x-menu)"));
    }
    if let Some(twice) = elements
        .iter()
        .enumerate()
        .find_map(|(i, e)| elements[..i].contains(e).then_some(e))
    {
        return Err(format!("for names {twice} twice"));
    }
    match (&when, elements.is_empty(), value("for").is_some()) {
        (Some(when), true, _) => Err(format!("load=\"{}\" needs the element to watch: add for=\"x-…\", the name of the custom element this <script> defines", when.written())),
        (None, true, true) => Err("for names no element: write the name of the custom element this <script> defines (for=\"x-…\"), or leave for out (the JS is then loaded on every page)".into()),
        _ => Ok(Loading { elements, when }),
    }
}

/// The media query of `load="media …"`, with each run of whitespace as one space. Hermet checks what it can without a
/// browser: that there is a query, its characters (the ones a media query is written with, none of which needs escaping
/// in the loader), and its brackets. Whether a browser knows the query is not checked: one it does not know never matches.
fn media_query(written: &str) -> Result<String, String> {
    let query = written
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let example = "load=\"media (max-width: 600px)\"";
    if query.is_empty() {
        return Err(format!("load=\"media\" needs the media query: {example}"));
    }
    if query.len() > 200 {
        return Err(format!(
            "the media query of load is {} bytes long, and at most 200 are allowed",
            query.len()
        ));
    }
    if let Some(bad) = query
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || " ():.,-/%<>=+*_".contains(*c)))
    {
        return Err(format!("the media query of load has {bad:?}, which a media query is not written with: {example}"));
    }
    let mut depth = 0i32;
    for c in query.chars() {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        if depth < 0 {
            break;
        }
    }
    if depth != 0 {
        return Err(format!(
            "the brackets of the media query of load do not match: {example}"
        ));
    }
    Ok(query)
}

/// A custom element's name as Hermet reads it in `for`: lowercase ASCII letters, digits and `-`, starting with a letter,
/// with at least one `-` and none at the end. (HTML allows more characters; these are the ones a selector and a JSON
/// string take as they are.)
fn custom_element_name_ok(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.contains('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// The inline script that loads the Client Island JS that is not loaded with the page (`load`), each file once.
///
/// - `load="hover"`: when the pointer first comes over one of the named elements, or the keyboard focus first enters it.
///   `pointerover` also comes before a touch's `pointerdown`, so a first tap starts the load; the tap itself is not
///   replayed. One listener on the window for each event, in the capture phase: it sees elements that arrive later (a
///   Server Island's fragment) and elements inside an open shadow root (`composedPath`). Once every file has been asked
///   for, the listeners return at once.
/// - `load="visible"`: when one of the named elements comes within [`VISIBLE_MARGIN`] of the part of the page on screen
///   (an `IntersectionObserver`).
/// - `load="media …"`: when the page has one of the named elements and the media query matches: at once, or when it
///   starts to match (`matchMedia`).
///
/// For the last two the loader has to find the elements: while the document is loading it schedules an early
/// `requestAnimationFrame` scan (so above-the-fold islands do not wait for a slow streamed Server Island) and a
/// `DOMContentLoaded` scan (cancelling the pending frame if parsing finishes first), or runs at once if already parsed.
/// It scans the document including open shadow roots it meets, and attaches a `MutationObserver` only when the page can
/// add elements later (a Server Island's `[data-island]`, a `script[type="module"]`, a `load="hover"` element, or right
/// before a lazy import starts while other `visible`/`media` assets remain unresolved). A shadow root that a script
/// attaches after that, to an element that is already in the page, adds nothing to the document that an observer is told
/// of, so the loader does not find what is put in it (the README says so: such a Client Island is written without
/// `load`). The loader replaces no function of the page. It creates `IntersectionObserver` lazily, unobserves elements
/// and removes `matchMedia` listeners as each file loads, disconnects `IntersectionObserver` once every visible file has
/// loaded, and disconnects `MutationObserver` when there is nothing left to load.
///
/// `media` loads for an element that is in the page when the query matches: one that was there and has been removed
/// does not count.
///
/// A file that several elements share is asked for once: all of its elements are taken out together, and if the import
/// fails (the network) they are put back together, so the next time tries again (the next hover, the next time the
/// element comes on screen, the next time the query starts to match).
pub fn loader(later: &[Later], base_path: &str) -> String {
    let map = |want: fn(&When) -> bool| -> String {
        let entries: Vec<String> = later
            .iter()
            .filter(|l| want(&l.when))
            .flat_map(|l| {
                l.elements
                    .iter()
                    .map(move |e| format!("[{e:?},{:?}]", format!("{base_path}{}", l.path)))
            })
            .collect();
        format!("new Map([{}])", entries.join(","))
    };
    let mut out = String::from(
        "(()=>{let p=0,S=0,D=()=>{},E=()=>{};const L=(m,k,a,b)=>{const u=m.get(k);if(u){const s=[...m.keys()].filter(x=>m.get(x)===u);for(const x of s)m.delete(x);p++;a&&a();import(u).then(()=>{p--;b&&b(s,1);D()},()=>{p--;b&&b(s,0);for(const x of s)m.set(x,u)})}};",
    );
    let has_hover = later.iter().any(|l| l.when == When::Hover);
    if has_hover {
        out.push_str(&format!(
            "const h={},go=e=>{{if(!h.size)return;for(const n of e.composedPath())L(h,n.localName,E)}};addEventListener(\"pointerover\",go,{{capture:true,passive:true}});addEventListener(\"focusin\",go,true);",
            map(|w| *w == When::Hover)
        ));
    }
    if later.iter().any(|l| l.when != When::Hover) {
        // The media query of each element. Its characters need no escaping in a string (media_query), but `<` is
        // written as an escape: no `</` or `<!--` can then be in the script
        let queries: Vec<String> = later
            .iter()
            .filter_map(|l| match &l.when {
                When::Media(query) => Some(
                    l.elements
                        .iter()
                        .map(move |e| format!("{e:?}:\"{}\"", query.replace('<', "\\x3c"))),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        let watch = if has_hover {
            "[\"[data-island]\",'script[type=\"module\"]',...h.keys()].join(\",\")"
        } else {
            "'[data-island],script[type=\"module\"]'"
        };
        out.push_str(&format!(
            "let io,pv=0,pm=0,O=0,F=0;const v={},q={},Q={{{}}},V=new Map,W=new Map,Z=new WeakSet,U=[],M={},uv=s=>{{for(const x of s){{const e=V.get(x);if(e){{for(const n of e)io.unobserve(n);V.delete(x)}}}}}},um=s=>{{for(const x of s){{const w=W.get(x);if(w){{w.x.removeEventListener(\"change\",w.f);W.delete(x)}}}}}},see=n=>{{if(n&&n.nodeType===1){{const k=n.localName;if(v.has(k)){{if(!io)io=new IntersectionObserver(es=>{{for(const e of es)if(e.isIntersecting)L(v,e.target.localName,()=>{{pv++;E()}},(s,ok)=>{{pv--;if(ok&&io)uv(s)}})}},{{rootMargin:\"{VISIBLE_MARGIN}\"}});let e=V.get(k);if(!e)V.set(k,e=new Set);if(!e.has(n)){{e.add(n);io.observe(n)}}}}if(q.has(k)){{let w=W.get(k);if(!w){{const x=matchMedia(Q[k]),s=new Set;w={{x,s,f:()=>{{for(const e of s)e.isConnected||s.delete(e);if(s.size&&x.matches)L(q,k,()=>{{pm++;E()}},(s,ok)=>{{pm--;if(ok)um(s)}})}}}};x.addEventListener(\"change\",w.f);W.set(k,w)}}w.s.add(n);w.f()}}if(n.shadowRoot)R(n.shadowRoot);for(const c of n.children)see(c)}}}},mo=new MutationObserver(rs=>{{if(S||(!v.size&&!q.size))return;for(const r of rs)for(const n of r.addedNodes)see(n)}}),R=r=>{{if(!S&&!Z.has(r)){{Z.add(r);if(O)mo.observe(r,{{childList:true,subtree:true}});else U.push(r);for(const c of r.children)see(c)}}}},I=()=>{{if(S)return;if(!O&&(!document.querySelector||document.querySelector(M)))E();see(document.documentElement)}},P=()=>{{F=0;if(S||document.readyState!==\"loading\")return;if(!document.body){{F=requestAnimationFrame(P);return}}I()}};E=()=>{{if(S||O||(!v.size&&!q.size))return;O=1;if(!Z.has(document)){{Z.add(document);mo.observe(document,{{childList:true,subtree:true}})}}for(const r of U)mo.observe(r,{{childList:true,subtree:true}});U.length=0}};D=()=>{{if(io&&!v.size&&!pv){{io.disconnect();io=null}}if(!S&&!v.size&&!q.size&&!pv&&!pm){{S=1;mo.disconnect();U.length=0}}}};if(document.readyState===\"loading\"){{if(typeof requestAnimationFrame==\"function\")F=requestAnimationFrame(P);addEventListener(\"DOMContentLoaded\",()=>{{if(F&&typeof cancelAnimationFrame==\"function\")cancelAnimationFrame(F);F=0;I()}},{{once:true}})}}else I();",
            map(|w| *w == When::Visible),
            map(|w| matches!(w, When::Media(_))),
            queries.join(","),
            watch
        ));
    }
    out.push_str("})()");
    out
}

/// What to write instead of a static `import` (or `export … from`), found in `what`. Safari stops a file loaded that way
/// under a policy of hashes, whatever the import map says, so the build stops it for every browser (Issue #53).
pub fn static_import_problem(found: &crate::js::StaticImport, what: &str) -> String {
    format!(
        "{} is a static import, and {what} cannot have one: Safari stops the imported file under Hermet's Content-Security-Policy (scripts are allowed by hash only). Put the file in src/modules/ and load it where it is used, with const {{ … }} = await import(\"<its name>\")",
        found.form
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_script_sinks_are_refused() {
        let ok = "const li = tpl.content.firstElementChild.cloneNode(true);\nli.querySelector('a').textContent = h.textContent;\nel.replaceChildren(li);";
        assert!(check_script(ok).is_none());
        for bad in [
            "el.innerHTML = s",
            "el.outerHTML = s",
            "el.insertAdjacentHTML('beforeend', s)",
            "el.setHTMLUnsafe(s)",
            "Document.parseHTMLUnsafe(s)",
            "range.createContextualFragment(s)",
            "new DOMParser().parseFromString(s, 'text/html')",
            "document.write(s)",
            "frame.srcdoc = s",
            "eval(s)",
            "new Function(s)",
            "trustedTypes.createPolicy('x', {})",
        ] {
            assert!(check_script(bad).is_some(), "{bad}");
        }
        // `eval(` and `Function(` at the end of a longer name are ordinary calls
        for ok in [
            "handlerFunction(e)",
            "isFunction(x)",
            "retrieval(id)",
            "$eval(x)",
            "my_eval(x)",
        ] {
            assert!(check_script(ok).is_none(), "{ok}");
        }
        for bad in [
            "window.eval(s)",
            "globalThis.Function(s)",
            "x = eval(s)",
            "(eval(s))",
            "\neval(s)",
            "a;Function(s)()",
        ] {
            assert!(check_script(bad).is_some(), "{bad}");
        }
    }

    /// One file after the other: what each `<script>` is, and the first thing that is wrong with one, in the order
    /// the build has always reported it
    #[test]
    fn the_script_of_a_file_is_read_with_what_the_files_before_took() {
        let of = |src: &str| crate::extract_scripts_mapped(src);
        let mut scripts = Scripts::new(false);
        // No <script>: nothing to read, and nothing taken
        assert_eq!(
            scripts.read("src/components/card.html", "card.html", &of("<p>{x}</p>")),
            Ok(None)
        );
        assert_eq!(scripts.file_named("card"), None);
        // The name of the asset is the file's, in lowercase; for and load are read from the start tag
        let menu = of("<x-menu></x-menu>\n<script type=\"module\" for=\"x-menu x-item\" load=\"hover\">let a = 1;</script>");
        let read = scripts
            .read("src/components/nav/Menu.html", "Menu.html", &menu)
            .unwrap()
            .unwrap();
        assert_eq!(
            (read.stem.as_str(), read.body, &read.loading),
            (
                "menu",
                "let a = 1;",
                &Loading {
                    elements: vec!["x-menu".into(), "x-item".into()],
                    when: Some(When::Hover)
                }
            )
        );
        assert_eq!(
            scripts.file_named("menu"),
            Some("src/components/nav/Menu.html")
        );
        let problem = |scripts: &mut Scripts, file: &str, name: &str, src: &str| {
            let problem = scripts.read(file, name, &of(src)).unwrap_err();
            (problem.code, problem.message)
        };
        let two = "<script type=\"module\">a()</script><script type=\"module\">b()</script>";
        assert_eq!(
            problem(&mut scripts, "src/components/two.html", "two.html", two),
            (
                "html.client_many_scripts",
                "only one <script> is allowed".to_string()
            )
        );
        let (code, message) = problem(
            &mut scripts,
            "src/components/sink.html",
            "sink.html",
            "<script type=\"module\">el.innerHTML = s</script>",
        );
        assert!(
            code == "html.client_script"
                && message.starts_with("innerHTML is not allowed in a Client Island <script>."),
            "{message}"
        );
        let (code, _) = problem(
            &mut scripts,
            "src/components/a b.html",
            "a b.html",
            "<script type=\"module\">a()</script>",
        );
        assert_eq!(code, "html.client_name");
        // The name of a file that was read, in another folder and in another case
        let (code, message) = problem(
            &mut scripts,
            "src/components/menu.html",
            "menu.html",
            "<script type=\"module\">a()</script>",
        );
        assert_eq!((code, message.as_str()), ("html.client_name_taken", "src/components/nav/Menu.html and src/components/menu.html both have a <script>, and both would be served as /assets/menu.<hash>.js. Rename one of the files"));
        let (code, message) = problem(
            &mut scripts,
            "src/components/idle.html",
            "idle.html",
            "<script type=\"module\" for=\"x-idle\" load=\"idle\">a()</script>",
        );
        assert!(
            code == "html.client_load" && message.starts_with("load=\"idle\" is not a way to load"),
            "{message}"
        );
        // An element a file before named. The elements of a file that had a problem are not taken
        let (code, message) = problem(
            &mut scripts,
            "src/components/item.html",
            "item.html",
            "<script type=\"module\" for=\"x-item\">a()</script>",
        );
        assert_eq!((code, message.as_str()), ("html.client_load", "for=\"x-item\" is also on the <script> of src/components/nav/Menu.html: one <script> per element name"));
        assert!(scripts
            .read(
                "src/components/wait.html",
                "wait.html",
                &of("<script type=\"module\" for=\"x-idle\">a()</script>")
            )
            .is_ok());
        assert_eq!(scripts.file_named("two"), None);

        // An `extracted` whose attributes were taken away: a problem, and the file's name is still free, so the file
        // is read once it is passed as it was extracted
        let whole = of("<script type=\"module\" for=\"x-late\">a()</script>");
        let mut emptied = of("<script type=\"module\" for=\"x-late\">a()</script>");
        emptied.attrs.clear();
        let missing = scripts
            .read("src/components/late.html", "late.html", &emptied)
            .unwrap_err();
        assert!(
            missing.code == "html.client_load"
                && missing
                    .message
                    .starts_with("the <script> has no list of its attributes"),
            "{missing:?}"
        );
        assert_eq!(scripts.file_named("late"), None);
        assert_eq!(
            scripts
                .read("src/components/late.html", "late.html", &whole)
                .unwrap()
                .unwrap()
                .loading
                .elements,
            ["x-late"]
        );

        // A static import is stopped on a site with modules, and on no other
        let import = "<script type=\"module\">\nimport { a } from \"./a.js\";\na();</script>";
        assert!(Scripts::new(false)
            .read("src/components/part.html", "part.html", &of(import))
            .is_ok());
        let (code, message) = problem(
            &mut Scripts::new(true),
            "src/components/part.html",
            "part.html",
            import,
        );
        assert!(
            code == "html.client_import"
                && message.starts_with("line 2 of the <script>: ")
                && message
                    .contains("is a static import, and a Client Island <script> cannot have one"),
            "{message}"
        );
    }

    /// A <script> read beside the site's (a folder's layout.html): the rules of a Client Island's, without a name of
    /// the file, and with the site's elements taken
    #[test]
    fn a_script_beside_the_site_s_follows_the_same_rules_and_takes_nothing() {
        let of = |src: &str| crate::extract_scripts_mapped(src);
        let mut site = Scripts::new(true);
        site.read(
            "src/components/menu.html",
            "menu.html",
            &of("<script type=\"module\" for=\"x-menu\">a()</script>"),
        )
        .unwrap();
        assert_eq!(site.file_for("x-menu"), Some("src/components/menu.html"));
        assert_eq!(site.read_beside(&of("<main>{body}</main>")), Ok(None));
        let fold = of("<x-fold>{nav}</x-fold>\n<script type=\"module\" for=\"x-fold\" load=\"visible\">b()</script>");
        let read = site.read_beside(&fold).unwrap().unwrap();
        assert_eq!(
            read,
            (
                "b()",
                Loading {
                    elements: vec!["x-fold".into()],
                    when: Some(When::Visible)
                }
            )
        );
        // Nothing is kept: read again (another folder), the same element is free, and the site's files see no name taken
        assert_eq!(
            site.read_beside(&fold).unwrap().unwrap().1.elements,
            ["x-fold"]
        );
        assert_eq!(
            (site.file_for("x-fold"), site.file_named("layout")),
            (None, None)
        );
        let code = |src: &str| site.read_beside(&of(src)).unwrap_err();
        assert_eq!(
            code("<script type=\"module\">a()</script><script type=\"module\">b()</script>").code,
            "html.client_many_scripts"
        );
        assert_eq!(
            code("<script type=\"module\">document.write(s)</script>").code,
            "html.client_script"
        );
        assert_eq!(
            code("<script type=\"module\">\nimport { a } from \"./a.js\";</script>").code,
            "html.client_import"
        );
        assert_eq!(
            code("<script type=\"module\" load=\"hover\">a()</script>").code,
            "html.client_load"
        );
        // An element of the site: both scripts would be on the folder's pages
        let taken = code("<script type=\"module\" for=\"x-menu\">a()</script>");
        assert_eq!((taken.code, taken.message.as_str()), ("html.client_load", "for=\"x-menu\" is also on the <script> of src/components/menu.html: one <script> per element name"));
    }

    /// The import map: the modules by name, URL and integrity; the JS loaded later by URL and integrity alone
    #[test]
    fn the_import_map_names_modules_and_holds_the_integrity_of_what_loads_later() {
        let modules = [BuiltModule {
            name: "chart",
            path: "/assets/chart.1.js",
            integrity: "AAA=",
        }];
        let later = [Later {
            elements: vec!["x-menu".into()],
            when: When::Hover,
            path: "/assets/menu.2.js".into(),
            integrity: "BBB=".into(),
            body: String::new(),
        }];
        assert_eq!(import_map(&modules, &[], ""), "{\"imports\":{\"chart\":\"/assets/chart.1.js\"},\"integrity\":{\"/assets/chart.1.js\":\"sha256-AAA=\"}}");
        assert_eq!(
            import_map(&[], &later, ""),
            "{\"imports\":{},\"integrity\":{\"/assets/menu.2.js\":\"sha256-BBB=\"}}"
        );
        assert_eq!(import_map(&modules, &later, ""), "{\"imports\":{\"chart\":\"/assets/chart.1.js\"},\"integrity\":{\"/assets/chart.1.js\":\"sha256-AAA=\",\"/assets/menu.2.js\":\"sha256-BBB=\"}}");
    }
}
