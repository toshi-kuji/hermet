//! The render program static generation runs (`hermet build`): it writes every page the manifest declares with
//! `.prerender(…)`, as `hermet::render_main!` does, and `llms-full.txt` beside them (the whole guide as one Markdown
//! file for AI agents, `hermet_website::llms`; `public/llms.txt` is its index).

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    use std::process::ExitCode;

    let pages = hermet::render_main(hermet_website::manifest::app);
    // Without the output directory, render_main has said how the program is called
    let Some(out) = std::env::args_os().nth(1).map(std::path::PathBuf::from).filter(|_| pages == ExitCode::SUCCESS) else { return pages };
    // The file, and its rule in _headers after the pages' rules: the same header as public/llms.txt is served with
    let written = hermet_website::pages::guide::llms_full().and_then(|text| {
        std::fs::write(out.join("llms-full.txt"), text).map_err(|e| e.to_string())?;
        let mut rules = std::fs::OpenOptions::new().append(true).create(true).open(out.join("_headers")).map_err(|e| e.to_string())?;
        rules.write_all(b"/llms-full.txt\n  X-Content-Type-Options: nosniff\n").map_err(|e| e.to_string())
    });
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("render: llms-full.txt: {why}");
            ExitCode::FAILURE
        }
    }
}
