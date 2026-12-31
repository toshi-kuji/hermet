//! The render program of the search test site (examples/search). Static generation (`hermet build`) reads
//! `[package.metadata.hermet.prerender] native = "hermet-search-render"` in the site's Cargo.toml and runs
//! `cargo run --locked -p hermet-search-render -- <temp dir>` on the build machine.
//!
//! 1. Read the notes (`../content/*.txt`: the first line is the title, the rest is the text)
//! 2. Make the search index from them, as an ES module, and hand it to Hermet (`hermet::built_modules`): it is
//!    written as `/assets/search-index.<hash>.js` and joins the import map and the policy of every page
//! 3. Write a page for each note and the index page (`hermet::write_prerendered`). Each has the search box, a Client
//!    Island of this package (`src/components/search.html`): Hermet writes its JS with the pages too

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use hermet::Markup;

/// Where the notes are
const CONTENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../content");

struct NotePage {
    title: String,
    text: String,
    search: Markup,
}
hermet::template!(NotePage, "pages/note.html");

/// The search box (a Client Island: its `<script>` is in the template)
struct SearchBox {
    label: &'static str,
}
hermet::template!(SearchBox, "components/search.html");

fn main() -> ExitCode {
    let Some(out) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: hermet-search-render <output directory> (passed by static generation in hermet build)");
        return ExitCode::from(2);
    };
    match run(&out, Path::new(CONTENT)) {
        Ok(report) => {
            println!("hermet-search-render: {report}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("hermet-search-render: {why}");
            ExitCode::FAILURE
        }
    }
}

fn run(out: &Path, content: &Path) -> Result<String, String> {
    // (URL, title, text), sorted by file name
    let mut notes = Vec::new();
    let mut names: Vec<PathBuf> = fs::read_dir(content)
        .map_err(|e| format!("cannot read {}: {e}", content.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "txt"))
        .collect();
    names.sort();
    for file in names {
        let all = fs::read_to_string(&file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let (title, text) = all.split_once('\n').ok_or_else(|| {
            format!(
                "{}: the first line is the title, the rest the text",
                file.display()
            )
        })?;
        let name = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        notes.push((
            format!("/notes/{name}/"),
            title.trim().to_string(),
            text.trim().to_string(),
        ));
    }

    // The search index: made here, from what the pages say. Before the first page is written
    let entries: Vec<String> = notes
        .iter()
        .map(|(url, title, text)| {
            format!(
                "{{\"url\":{},\"title\":{},\"text\":{}}}",
                json(url),
                json(title),
                json(&format!("{title} {text}").to_lowercase())
            )
        })
        .collect();
    let index = format!("export const pages = [{}];\n", entries.join(","));
    let generated = hermet::built_modules(hermet::generated!(), &[("search-index", &index)])?;

    let search = || {
        Markup::of(&SearchBox {
            label: "Search the notes",
        })
    };
    let mut urls = vec!["/".to_string()];
    hermet::write_prerendered(
        out,
        generated,
        "/",
        &NotePage {
            title: "Notes".to_string(),
            text: format!("{} notes.", notes.len()),
            search: search(),
        },
    )?;
    for (url, title, text) in &notes {
        hermet::write_prerendered(
            out,
            generated,
            url,
            &NotePage {
                title: title.clone(),
                text: text.clone(),
                search: search(),
            },
        )?;
        urls.push(url.clone());
    }
    hermet::write_sitemap(
        out,
        generated,
        &urls.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    Ok(format!(
        "wrote {} pages and a search index of {} bytes",
        urls.len(),
        index.len()
    ))
}

/// `text` as a JSON string
fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
