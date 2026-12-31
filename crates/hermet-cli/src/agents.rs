//! `hermet agents`: the notes for AI coding agents that work on a Hermet site (2026-12-06, #102).
//!
//! Hermet is new, and an agent does not know it from its training: it writes a site the way the frameworks it knows
//! are written. The notes are the few rules that differ, the commands, and where the whole guide is. One text
//! (`templates/AGENTS.md`), given three ways:
//!
//! - `hermet new` writes it to `AGENTS.md` in the new site;
//! - `hermet agents` prints it, for a site that has none or keeps such notes in a file of another name
//!   (`hermet agents >> CLAUDE.md`);
//! - `hermet update` replaces the notes it finds under the site folder with the ones of its own version
//!   ([`crate::update`]).
//!
//! **The two lines around the notes.** The first names the notes and the version of the `hermet` that wrote them; the
//! last marks where they end and carries the SHA-256 of what is between the two. With them, a copy in a file can be
//! found, replaced without touching the owner's text around it, and told from a copy the owner changed: the text of
//! an older version has the hash its last line names, an edited one does not. No list of the notes of past versions is
//! kept in the executable.
//!
//! **What stays in step by itself, and what does not.** The version in the first line is this crate's. What the rules
//! say is kept true by people: in the pull request that changes Hermet, and in the release steps
//! (`.github/workflows/release.yml`). The tests below check what can be checked: the commands and the files the notes
//! name, and the address of the guide.

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

/// The notes, without the two lines around them.
const BODY: &str = include_str!("../templates/AGENTS.md");
const FIRST_START: &str = "<!-- hermet agents, ";
const LAST_START: &str = "<!-- end of hermet agents, sha256 ";
const LINE_END: &str = " -->";

/// A file larger than this is not searched for notes: notes for an agent are text a person reads.
const LARGEST_FILE: u64 = 1024 * 1024;
/// Folders that are not searched, wherever they are: what tools write, not what the owner keeps.
const SKIPPED_FOLDERS: [&str; 5] = [".git", "target", "node_modules", ".hermet", ".wrangler"];
/// The folder worker-build writes, directly in the site folder.
const BUILD_FOLDER: &str = "build";

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    if let Some(arg) = args.first() {
        return Err(format!("agents: unexpected argument: {arg}"));
    }
    print!("{}", notes());
    Ok(ExitCode::SUCCESS)
}

/// The notes as they are written: the first line, the text, the last line. Lines end with `\n`.
pub(crate) fn notes() -> String {
    let body = BODY.replace("\r\n", "\n");
    format!(
        "{FIRST_START}{}{LINE_END}\n{body}{LAST_START}{}{LINE_END}\n",
        env!("CARGO_PKG_VERSION"),
        hash(&body)
    )
}

fn hash(body: &str) -> String {
    hermet_syntax::hex(&hermet_syntax::sha256(body.as_bytes()))
}

/// Notes found in a file: where they are, and what is done with them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// The line of the first line (0-based)
    pub(crate) line: usize,
    /// The bytes of the notes in the file, from the first line to the end of the last (without its line ending)
    span: (usize, usize),
    /// Whether the notes' lines end with `\r\n`
    crlf: bool,
    pub(crate) state: State,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// The notes of this version
    Current,
    /// The notes of an older version, as that version wrote them: replaced. The version they name
    Old(String),
    /// Kept as they are: why
    Kept(String),
}

/// The notes in a text. A first line counts only alone on its line, at its start, and outside a fenced code block
/// (a text that shows the line as an example is not a copy of the notes).
pub(crate) fn find(text: &str) -> Vec<Found> {
    let own = notes();
    let mut found = Vec::new();
    // Each line: where it starts, and its text without the line ending
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, line.strip_suffix('\n').unwrap_or(line)));
        at += line.len();
    }
    let version_of = |line: &str| {
        line.trim_end()
            .strip_prefix(FIRST_START)
            .and_then(|rest| rest.strip_suffix(LINE_END))
            .map(str::to_string)
    };
    let mut fence: Option<&str> = None;
    let mut index = 0;
    while index < lines.len() {
        let (start, line) = lines[index];
        index += 1;
        let trimmed = line.trim_start();
        match fence {
            Some(marks) => {
                if trimmed.starts_with(marks) {
                    fence = None;
                }
                continue;
            }
            None => {
                if let Some(marks) = ["```", "~~~"]
                    .into_iter()
                    .find(|marks| trimmed.starts_with(marks))
                {
                    fence = Some(marks);
                    continue;
                }
            }
        }
        let Some(version) = version_of(line) else {
            continue;
        };
        let first = index - 1;
        // The last line: before the next first line, or the notes have no end
        let mut last = None;
        while index < lines.len() {
            let (_, line) = lines[index];
            if version_of(line).is_some() {
                break;
            }
            index += 1;
            if line.starts_with("<!-- end of hermet agents") {
                last = Some(index - 1);
                break;
            }
        }
        let crlf = line.ends_with('\r');
        let Some(last) = last else {
            found.push(Found { line: first, span: (start, start + line.len()), crlf, state: State::Kept("they have no last line (<!-- end of hermet agents, … -->), so where they end cannot be told".to_string()) });
            continue;
        };
        let (last_start, last_line) = lines[last];
        let end = last_start + last_line.trim_end_matches('\r').len();
        let body_start = lines[first + 1].0;
        let body = text[body_start..last_start].replace("\r\n", "\n");
        let written = text[start..end].replace("\r\n", "\n");
        let state = if written == own.trim_end_matches('\n') {
            State::Current
        } else {
            match last_line.trim_end().strip_prefix(LAST_START).and_then(|rest| rest.strip_suffix(LINE_END)) {
                Some(named) if named == hash(&body) => match (crate::update::version(&format!("v{version}")), crate::update::version(concat!("v", env!("CARGO_PKG_VERSION")))) {
                    (Some(theirs), Some(ours)) if theirs > ours => State::Kept(format!("they are the notes of hermet {version}, newer than this hermet")),
                    (Some(_), _) => State::Old(version),
                    (None, _) => State::Kept(format!("their first line names no version of Hermet (\"{version}\")")),
                },
                Some(_) => State::Kept("their text was changed since hermet wrote it".to_string()),
                None => State::Kept("their last line does not carry the hash of the text, so whether the text was changed cannot be told".to_string()),
            }
        };
        found.push(Found {
            line: first,
            span: (start, end),
            crlf,
            state,
        });
    }
    found
}

/// The text with its old notes replaced by the notes of this version. Everything outside them stays, and the new
/// notes' lines end as the old ones did.
pub(crate) fn replaced(text: &str, found: &[Found]) -> String {
    let mut out = text.to_string();
    let own = notes();
    let own = own.trim_end_matches('\n');
    // From the end, so that an earlier place is not moved by a later one
    for notes in found
        .iter()
        .rev()
        .filter(|f| matches!(f.state, State::Old(_)))
    {
        let new = if notes.crlf {
            own.replace('\n', "\r\n")
        } else {
            own.to_string()
        };
        out.replace_range(notes.span.0..notes.span.1, &new);
    }
    out
}

/// The files under a folder that have notes: each with its text and what was found. The folder is searched to its
/// depth. Not searched: what a symbolic link leads to (a file outside the site is not this command's to change), the
/// folders tools write ([`SKIPPED_FOLDERS`], and `build` directly in the site folder), files larger than
/// [`LARGEST_FILE`], and files that are not UTF-8 text or cannot be read.
pub(crate) fn search(site: &Path) -> Vec<(PathBuf, String, Vec<Found>)> {
    let mut out = Vec::new();
    let mut folders = vec![site.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            // The type of the entry itself: a symbolic link is neither a file nor a folder here
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let name = entry.file_name();
            if kind.is_dir() {
                let skipped = SKIPPED_FOLDERS.iter().any(|skipped| name == *skipped)
                    || (folder == site && name == BUILD_FOLDER);
                if !skipped {
                    folders.push(path);
                }
            } else if kind.is_file() {
                if entry.metadata().map_or(true, |m| m.len() > LARGEST_FILE) {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                if !text.contains(FIRST_START) {
                    continue;
                }
                let found = find(&text);
                if !found.is_empty() {
                    out.push((path, text, found));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes as an older `hermet` wrote them: another version and another text, with the hash of that text.
    fn older(version: &str, body: &str) -> String {
        format!(
            "{FIRST_START}{version}{LINE_END}\n{body}{LAST_START}{}{LINE_END}\n",
            hash(body)
        )
    }

    #[test]
    fn the_notes_are_short_and_carry_their_version_and_the_hash_of_their_text() {
        let notes = notes();
        let lines: Vec<&str> = notes.lines().collect();
        assert_eq!(
            lines[0],
            concat!("<!-- hermet agents, ", env!("CARGO_PKG_VERSION"), " -->")
        );
        let last = lines.last().unwrap();
        let named = last
            .strip_prefix("<!-- end of hermet agents, sha256 ")
            .and_then(|rest| rest.strip_suffix(" -->"))
            .unwrap();
        assert_eq!(named.len(), 64);
        assert_eq!(
            named,
            hash(
                &lines[1..lines.len() - 1]
                    .iter()
                    .map(|l| format!("{l}\n"))
                    .collect::<String>()
            )
        );
        assert!(notes.ends_with(" -->\n") && !notes.contains('\r'));
        // Short enough to be read whole each time: the rules, the commands, where the guide is
        assert!(
            lines.len() <= 57
                && lines[1..lines.len() - 1]
                    .iter()
                    .all(|l| l.chars().count() <= 80),
            "{} lines",
            lines.len()
        );
        // And what this command finds in them is the notes of this version
        assert_eq!(
            find(&notes),
            [Found {
                line: 0,
                span: (0, notes.len() - 1),
                crlf: false,
                state: State::Current
            }]
        );
    }

    /// What can be checked without a person: the commands and the files the notes name, and the guide's address.
    #[test]
    fn what_the_notes_name_is_there() {
        let named: Vec<&str> = BODY.split('`').skip(1).step_by(2).collect();
        // Every `hermet <command>` is a command of this CLI
        let commands: Vec<&str> = named
            .iter()
            .filter_map(|n| n.strip_prefix("hermet "))
            .collect();
        assert_eq!(
            commands,
            ["check", "check --full", "build", "dev", "update", "check"]
        );
        for command in commands {
            // The command is the first word; what follows it is a flag of that command, named in its help too
            let (name, flag) = command.split_once(' ').unwrap_or((command, ""));
            let help =
                crate::help::asked(&[name.to_string(), "--help".to_string()]).expect(command);
            assert!(help.contains(flag), "{command}");
        }
        // Every file is one hermet new writes, except the one the notes say not to add, and the layout a folder of
        // Markdown can have (a site adds that folder itself)
        let written = crate::new::files("site", None).unwrap();
        let files: Vec<&str> = named
            .iter()
            .copied()
            .filter(|n| {
                [".rs", ".html", ".toml", ".md"]
                    .iter()
                    .any(|end| n.ends_with(end))
            })
            .collect();
        assert_eq!(
            files,
            [
                "src/pages/home.html",
                "src/pages/home.rs",
                "src/manifest.rs",
                "layout.html",
                "cloudflare.rs",
                "wrangler.toml",
                "Cargo.toml"
            ]
        );
        for file in files
            .iter()
            .filter(|f| !["wrangler.toml", "layout.html"].contains(*f))
        {
            assert!(written.iter().any(|(name, _)| name == file), "{file}");
        }
        // The whole guide is where the website writes it, on the site's own address
        assert!(BODY.contains("https://hermet.build/llms-full.txt"));
        let website = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../website");
        // The package on crates.io has no website beside it: the check is for the repository
        if website.is_dir() {
            assert!(fs::read_to_string(website.join("src/bin/render.rs"))
                .unwrap()
                .contains("write(\"llms-full.txt\""));
            assert!(fs::read_to_string(website.join("cloudflare.rs"))
                .unwrap()
                .contains("hermet.build"));
        }
    }

    #[test]
    fn old_notes_are_replaced_and_what_is_around_them_stays() {
        let old = older("0.0.1", "# Old notes\n\nA rule.\n");
        let text = format!("# My site\n\nMine, before.\n\n{old}\nMine, after.\n");
        let found = find(&text);
        assert_eq!(
            found.iter().map(|f| (f.line, &f.state)).collect::<Vec<_>>(),
            [(4, &State::Old("0.0.1".to_string()))]
        );
        assert_eq!(
            replaced(&text, &found),
            format!("# My site\n\nMine, before.\n\n{}\nMine, after.\n", notes())
        );
        // Run again, there is nothing to do
        assert_eq!(find(&replaced(&text, &found))[0].state, State::Current);

        // Lines that end with \r\n (a checkout on Windows): the same notes, and the new ones end the same way
        let text = text.replace('\n', "\r\n");
        let found = find(&text);
        assert_eq!(found[0].state, State::Old("0.0.1".to_string()));
        let new = replaced(&text, &found);
        assert_eq!(
            new,
            format!("# My site\n\nMine, before.\n\n{}\nMine, after.\n", notes())
                .replace('\n', "\r\n")
        );
        assert_eq!(find(&new)[0].state, State::Current);

        // Two copies in one file (hermet agents >> twice), and a file that ends without a line ending
        let text = format!("{old}between\n{}", old.trim_end());
        let found = find(&text);
        assert_eq!(found.len(), 2);
        assert_eq!(
            replaced(&text, &found),
            format!("{}between\n{}", notes(), notes().trim_end())
        );

        // The same text under another version (a release that did not change the notes): the two lines follow
        let same = notes().replace(
            concat!("agents, ", env!("CARGO_PKG_VERSION")),
            "agents, 0.0.1",
        );
        assert_eq!(find(&same)[0].state, State::Old("0.0.1".to_string()));
        assert_eq!(replaced(&same, &find(&same)), notes());
    }

    #[test]
    fn notes_that_were_changed_or_cannot_be_judged_are_kept() {
        let old = older("0.0.1", "# Old notes\n\nA rule.\n");
        let kept = |text: &str| match &find(text)[..] {
            [Found {
                state: State::Kept(why),
                ..
            }] => {
                assert_eq!(replaced(text, &find(text)), text);
                why.clone()
            }
            other => panic!("{other:?}"),
        };
        // A rule the owner changed, and a line the owner added between the two lines
        assert!(
            kept(&old.replace("A rule.", "My rule.")).contains("was changed since hermet wrote it")
        );
        assert!(kept(&old.replace("A rule.\n", "A rule.\nAnd mine.\n")).contains("was changed"));
        // The notes of this version, edited
        assert!(
            kept(&notes().replacen(BODY, &format!("My rule.\n{BODY}"), 1)).contains("was changed")
        );
        // No last line; a last line without a hash (cut short by hand)
        assert!(kept(old.rsplit_once("<!-- end").unwrap().0).contains("no last line"));
        assert!(kept(&format!(
            "{}<!-- end of hermet agents -->\n",
            old.rsplit_once("<!-- end").unwrap().0
        ))
        .contains("does not carry the hash"));
        // Newer than this hermet: not moved back. A first line that names no version
        assert!(kept(&older("999.0.0", "# Newer\n"))
            .contains("the notes of hermet 999.0.0, newer than this hermet"));
        assert!(kept(&older("soon", "# Notes\n")).contains("names no version"));
        // Notes without a last line, then whole ones: the first is kept, the second replaced
        let text = format!("{}{old}", old.rsplit_once("<!-- end").unwrap().0);
        let found = find(&text);
        assert!(
            matches!(
                (&found[0].state, &found[1].state),
                (State::Kept(_), State::Old(_))
            ),
            "{found:?}"
        );
        assert!(replaced(&text, &found).ends_with(&notes()));
    }

    #[test]
    fn a_first_line_that_is_shown_and_not_written_is_not_the_notes() {
        let old = older("0.0.1", "# Old notes\n");
        // In a fenced code block, inside a line, after spaces
        for text in [
            format!("An example:\n\n```markdown\n{old}```\n"),
            format!("~~~\n{old}~~~\n"),
            format!("The line `{}` is the first.\n", old.lines().next().unwrap()),
            format!("  {old}"),
        ] {
            assert_eq!(find(&text), [], "{text}");
        }
        // After the block, the notes count again
        assert_eq!(find(&format!("```\n{old}```\n{old}")).len(), 1);
    }

    #[test]
    fn the_site_folder_is_searched_to_its_depth_but_not_past_a_link_or_into_what_tools_write() {
        let dir = std::env::temp_dir().join(format!("hermet-agents-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let old = older("0.0.1", "# Old notes\n");
        let site = dir.join("site");
        for file in [
            "AGENTS.md",
            "CLAUDE.md",
            ".github/copilot-instructions.md",
            ".cursor/rules/hermet.mdc",
            "docs/build/notes.txt",
            "target/AGENTS.md",
            "build/AGENTS.md",
            ".hermet/AGENTS.md",
            "sub/node_modules/x/AGENTS.md",
            ".git/AGENTS.md",
        ] {
            fs::create_dir_all(site.join(file).parent().unwrap()).unwrap();
            fs::write(site.join(file), &old).unwrap();
        }
        fs::write(site.join("README.md"), "No notes here.\n").unwrap();
        fs::write(site.join("binary"), [0xff, 0xfe, 0x00]).unwrap();
        // Outside the site, and reached from it by links only
        fs::create_dir_all(dir.join("shared")).unwrap();
        fs::write(dir.join("shared/AGENTS.md"), &old).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("shared"), site.join("linked")).unwrap();
            std::os::unix::fs::symlink(dir.join("shared/AGENTS.md"), site.join("LINKED.md"))
                .unwrap();
        }
        let found: Vec<String> = search(&site)
            .into_iter()
            .map(|(path, _, _)| {
                path.strip_prefix(&site)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(
            found,
            [
                ".cursor/rules/hermet.mdc",
                ".github/copilot-instructions.md",
                "AGENTS.md",
                "CLAUDE.md",
                "docs/build/notes.txt"
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
