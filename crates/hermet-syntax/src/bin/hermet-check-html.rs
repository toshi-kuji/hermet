//! Command for running the trusted-HTML check from import tools (plan 10.3, D29).
//!
//! This is for catching problems early, not a guarantee. Hermet always runs the same check when it reads the HTML.
//!
//! Usage:
//!   hermet-check-html < body.html                 check one HTML document
//!   hermet-check-html --lines < bodies.jsonl       check one JSON string ("…") per line
//! If anything fails, prints the line and the reason, and exits with status 1.

use std::io::Read;

fn main() {
    let lines = std::env::args().any(|a| a == "--lines");
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .expect("cannot read standard input");
    let mut failed = 0;
    if lines {
        for (n, line) in input
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let html = match decode_json_string(line.trim()) {
                Some(h) => h,
                None => {
                    eprintln!("{}: not a valid JSON string", n + 1);
                    failed += 1;
                    continue;
                }
            };
            if let Err(e) = hermet_syntax::validate_trusted_html(&html) {
                eprintln!("{}: {e}", n + 1);
                failed += 1;
            }
        }
    } else if let Err(e) = hermet_syntax::validate_trusted_html(&input) {
        eprintln!("{e}");
        failed += 1;
    }
    std::process::exit(if failed > 0 { 1 } else { 0 });
}

/// Minimal JSON string parsing ("…" and \" \\ \n \t \uXXXX), to avoid adding a dependency.
fn decode_json_string(s: &str) -> Option<String> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            _ => return None,
        }
    }
    Some(out)
}
