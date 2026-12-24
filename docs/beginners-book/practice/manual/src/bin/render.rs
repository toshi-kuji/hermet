//! The render program of the manual. `hermet build` runs it on the build machine.
//!
//! 1. Read the articles (`content/*.txt`: the first line is the title, the rest is the text)
//! 2. Make the search index from them and register it as a JavaScript module
//! 3. Write the table of contents and a page for each article

// The build of the Worker compiles this program too (wasm32). There it has nothing to do, and `main` is empty
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use hermet::Markup;

/// Where the articles are
const CONTENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/content");

struct NotePage {
    title: String,
    text: String,
    search: Markup,
}
hermet::template!(NotePage, "pages/note.html");

/// The search box (a Client Island)
struct SearchBox {
    label: &'static str,
}
hermet::template!(SearchBox, "components/search.html");

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    let Some(out) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: render <output directory> (hermet build passes it)");
        return ExitCode::from(2);
    };
    match run(&out, Path::new(CONTENT)) {
        Ok(report) => {
            println!("manual: {report}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("manual: {why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run(out: &Path, content: &Path) -> Result<String, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(content)
        .map_err(|e| format!("cannot read {}: {e}", content.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|x| x == "txt"))
        .collect();
    files.sort();

    // (URL, title, text) of each article
    let mut notes = Vec::new();
    for file in files {
        let all = fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let (title, text) = all
            .split_once('\n')
            .ok_or_else(|| format!("{}: the first line is the title, the rest is the text", file.display()))?;
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        notes.push((format!("/notes/{name}/"), title.trim().to_string(), text.trim().to_string()));
    }

    // The search index, before the first page is written: every page names the same one
    let entries: Vec<String> = notes
        .iter()
        .map(|(url, title, text)| {
            let search = format!("{title} {text}").to_lowercase();
            format!("{{\"url\":{},\"title\":{},\"text\":{}}}", json(url), json(title), json(&search))
        })
        .collect();
    let index = format!("export const pages = [{}];\n", entries.join(","));
    let generated = hermet::built_modules(hermet::generated!(), &[("search-index", &index)])?;

    let page = |title: &str, text: &str| NotePage {
        title: title.to_string(),
        text: text.to_string(),
        search: Markup::of(&SearchBox { label: "手引きを検索" }),
    };
    let contents = page("ひだまり書店の手引き", &format!("全{}件。", notes.len()));
    hermet::write_prerendered(out, generated, "/", &contents)?;
    for (url, title, text) in &notes {
        hermet::write_prerendered(out, generated, url, &page(title, text))?;
    }
    Ok(format!("wrote {} pages and a search index of {} bytes", notes.len() + 1, index.len()))
}

/// `text` as a JSON string
fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
