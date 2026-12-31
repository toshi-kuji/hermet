//! Run with cargo test --release -p hermet-syntax --test fold_scaling -- --ignored --nocapture
use hermet_syntax::prerender::{fold_page_rules_for_build, output_file, parse_headers};
use std::time::Instant;

#[test]
#[ignore]
fn independent_folders() {
    // Two single-page folders per prefix exercise the second pass. Two pages
    // per folder also exercise the first pass, with and without a second pass.
    for (groups, folders, pages) in [
        (100, 2, 1),
        (200, 2, 1),
        (400, 2, 1),
        (1, 100, 2),
        (1, 200, 2),
    ] {
        let mut staged = String::new();
        let mut files = Vec::new();
        for g in 0..groups {
            for f in 0..folders {
                for p in 0..pages {
                    let path = format!("/g{g}/f{f}/page{p}/");
                    files.push(output_file(&path).unwrap());
                    staged.push_str(&format!("{path}\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  Cache-Control: no-cache\n"));
                }
            }
        }
        let mut times = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let (output, why) = fold_page_rules_for_build("", &staged, &files, "");
            times.push(start.elapsed());
            assert!(why.is_empty(), "{why:?}");
            let expected = if groups * folders <= 100 {
                groups * folders
            } else {
                groups
            };
            assert_eq!(parse_headers(&output).len(), expected);
        }
        times.sort();
        println!(
            "{groups} x {folders} x {pages} ({} pages), median of five: {:.2?}",
            files.len(),
            times[2]
        );
    }
}

#[test]
#[ignore]
fn scale_500_to_4000_pages() {
    for (pages, dirs) in [(500, 50), (1000, 100), (2000, 200), (4000, 400)] {
        let mut staged = String::new();
        let mut files = Vec::with_capacity(pages + 2);
        files.push("assets/app.js".to_string());
        files.push("favicon.svg".to_string());
        let current = "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n";
        for i in 0..pages {
            let dir = i % dirs;
            let group = dir / 10;
            let sub = dir % 10;
            let path = format!("/g{group:02}/d{sub}/p{i:04}/");
            files.push(output_file(&path).unwrap());
            staged.push_str(&format!(
                "{path}\n  Content-Security-Policy: default-src 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: strict-origin-when-cross-origin\n  Cache-Control: no-cache\n"
            ));
        }
        let mut times = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let (output, why) = fold_page_rules_for_build(current, &staged, &files, "");
            times.push(start.elapsed());
            assert!(why.is_empty(), "{why:?}");
            let expected = if dirs + 1 <= 100 { dirs } else { dirs / 10 };
            assert_eq!(parse_headers(&output).len(), expected);
        }
        times.sort();
        println!(
            "pages={pages:4} dirs={dirs:3}, median of five: {:.2?}",
            times[2]
        );
    }
}
