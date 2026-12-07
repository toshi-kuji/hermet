//! The render program static generation runs (`hermet build`): it writes every page the manifest declares with
//! `.prerender()` or `.prerender_each(…)`, as `hermet::render_main!` does, and the two files for AI agents beside them (`hermet_website::llms`):
//! `llms.txt`, the index of the guide, and `llms-full.txt`, the whole guide as one Markdown file.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    use std::process::ExitCode;

    let pages = hermet::render_main(hermet_website::manifest::app);
    // Without the output directory, render_main has said how the program is called
    let Some(out) = std::env::args_os().nth(1).map(std::path::PathBuf::from).filter(|_| pages == ExitCode::SUCCESS) else { return pages };
    // Each file, and its rule in _headers after the pages' rules. Content-Type: Static Assets answers a .txt file as
    // text/plain without a charset, and the files hold characters outside ASCII
    let write = |name: &str, text: Result<String, String>| -> Result<(), String> {
        std::fs::write(out.join(name), text?).map_err(|e| e.to_string())?;
        let mut rules = std::fs::OpenOptions::new().append(true).create(true).open(out.join("_headers")).map_err(|e| e.to_string())?;
        rules.write_all(format!("/{name}\n  Content-Type: text/plain; charset=utf-8\n  X-Content-Type-Options: nosniff\n").as_bytes()).map_err(|e| e.to_string())
    };
    let written = write("llms.txt", hermet_website::pages::guide::llms_index()).map_err(|why| format!("llms.txt: {why}")).and_then(|()| write("llms-full.txt", hermet_website::pages::guide::llms_full()).map_err(|why| format!("llms-full.txt: {why}")));
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("render: {why}");
            ExitCode::FAILURE
        }
    }
}
