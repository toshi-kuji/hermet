//! The render program static generation runs (`hermet build`): it writes every page the manifest declares with
//! `.prerender()` or `.prerender_each(…)`, as `hermet::render_main!` does, and the two files for AI agents beside them (`src/llms.rs`):
//! `llms.txt`, the index of the guide, and `llms-full.txt`, the whole guide as one Markdown file.

// The site, read from src/lib.rs as a module: the library is a cdylib alone, so that the Worker is built with LTO
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::…` in the site's files means the same here
#[cfg(not(target_arch = "wasm32"))]
use site::*;

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    use std::process::ExitCode;

    let figures = match pages::book::prepare() {
        Ok(figures) => figures,
        Err(err) => {
            eprintln!("render: prepare the book: {err}");
            return ExitCode::FAILURE;
        }
    };
    let pages = hermet::render_main(manifest::app);
    // Without the output directory, render_main has said how the program is called
    let Some(out) = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .filter(|_| pages == ExitCode::SUCCESS)
    else {
        return pages;
    };
    if let Err(err) = figures.write(&out) {
        eprintln!("render: write book diagrams: {err}");
        return ExitCode::FAILURE;
    }
    // Each file, and its rule in _headers after the pages' rules. Content-Type: Static Assets answers a .txt file as
    // text/plain without a charset, and the files hold characters outside ASCII
    let write = |name: &str, text: Result<String, String>| -> Result<(), String> {
        std::fs::write(out.join(name), text?).map_err(|e| e.to_string())?;
        let mut rules = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(out.join("_headers"))
            .map_err(|e| e.to_string())?;
        rules.write_all(format!("/{name}\n  Content-Type: text/plain; charset=utf-8\n  X-Content-Type-Options: nosniff\n").as_bytes()).map_err(|e| e.to_string())
    };
    let written = write("llms.txt", pages::guide::llms_index())
        .map_err(|why| format!("llms.txt: {why}"))
        .and_then(|()| {
            write("llms-full.txt", pages::guide::llms_full())
                .map_err(|why| format!("llms-full.txt: {why}"))
        });
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("render: {why}");
            ExitCode::FAILURE
        }
    }
}
