//! A post's input, as plain Rust (tested natively): the form's fields with their rules, and what a draft may hold.
//!
//! The three texts are checked by the rules on `PostInput` (Hermet reads them: trimmed, line ends as `\n`, lengths in
//! characters). The tags are this site's own check (`tags_refused`), added to the same reasons. Only an input with no
//! reason becomes a draft. For one that has any, the form's handler shows the posting page again with the input and
//! the reasons (422); see `src/api/posting.rs`.

use crate::tags;

pub const TITLE_MAX: usize = 120;
pub const SUMMARY_MAX: usize = 300;
pub const BODY_MAX: usize = 5000;
pub const TAGS_MAX: usize = 5;
/// Posts one author may have that are not published yet (submitted; the sample drafts count too)
pub const OWN_DRAFTS_MAX: u32 = 5;
/// Posts the whole site holds that are not published yet
pub const ALL_DRAFTS_MAX: u32 = 500;
/// One review page includes the full text of each submission.
pub const REVIEW_SIZE: u32 = 20;
pub const REVIEW_PAGES: u32 = ALL_DRAFTS_MAX.div_ceil(REVIEW_SIZE);

/// Both the Island and the decision forms read only a bounded page number.
pub fn review_page(value: Option<&str>) -> u32 {
    value
        .and_then(|s| s.parse().ok())
        .filter(|p| (1..=REVIEW_PAGES).contains(p))
        .unwrap_or(1)
}

pub fn review_url(page: u32) -> hermet::LocalUrl {
    let path = if page == 1 {
        "/review".to_string()
    } else {
        format!("/review?page={page}")
    };
    hermet::LocalUrl::new(&path).expect("a same-site path")
}

/// The longest slug before its ID (see `slug`)
pub const SLUG_WORDS_MAX: usize = 60;

/// What the posting form sends. The numbers are the constants above (a test holds them together), and the same as the
/// `maxlength` in `components/post_form.html`. The form is named, so the IDs of its reasons are `post-title-error`, …
#[derive(hermet::FormInput, Debug, Clone, PartialEq, Eq)]
#[form(id = "post")]
pub struct PostInput {
    #[field(required, max = 120)]
    pub title: String,
    #[field(required, max = 300)]
    pub summary: String,
    #[field(required, max = 5000)]
    pub body: String,
    /// Optional; checked by `tags_refused`
    pub tags: String,
}

/// A checked input: what a draft row holds. `tags` is in the column's one form (`tags::canonical`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub body: String,
    pub tags: String,
}

impl PostInput {
    /// The draft of an input whose tags passed `tags_refused`
    pub fn draft(self) -> Draft {
        Draft {
            tags: tags::canonical(&self.tags),
            title: self.title,
            summary: self.summary,
            body: self.body,
        }
    }
}

/// What is wrong with the tags as typed, if anything: each piece between commas must be a tag (it is not repaired),
/// and there are at most `TAGS_MAX`. Tags are optional.
pub fn tags_refused(typed: &str) -> Option<String> {
    let pieces: Vec<&str> = typed
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if pieces.iter().any(|t| !tags::valid_tag(t)) {
        Some("A tag is lowercase letters, digits and hyphens, with commas between tags (for example: cache, get-api).".to_string())
    } else if pieces.len() > TAGS_MAX {
        Some(format!("Too many tags: at most {TAGS_MAX}."))
    } else {
        None
    }
}

/// The reasons of the declared rules in this site's words (Hermet's wording is kept for the rest)
pub fn wording(_field: &str, reason: &hermet::Reason) -> Option<String> {
    matches!(reason, hermet::Reason::Missing)
        .then(|| "Write something here: spaces alone do not count.".to_string())
}

/// What the author is told when a limit on the number of drafts stopped the save: `own` is how many unpublished posts
/// the author has. Not about one field: the handler keeps it under the name `form`, and the form shows it above the fields.
pub fn limit_message(own: u32) -> String {
    if own >= OWN_DRAFTS_MAX {
        format!("You already have {OWN_DRAFTS_MAX} drafts, the most one author can keep in this demo. Your text is below, not saved.")
    } else {
        format!("This demo holds at most {ALL_DRAFTS_MAX} drafts and is full right now. Your text is below, not saved.")
    }
}

/// The slug a post gets when it is approved: the title's ASCII letters and digits in lowercase, the rest as single `-`, at most
/// `SLUG_WORDS_MAX` characters, then `-` and the post's ID in base 36. A title with none of those (Japanese, say) gives
/// `post`. The ID makes two posts with the same title differ.
pub fn slug(title: &str, id: u64) -> String {
    let mut words = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            words.push(c.to_ascii_lowercase());
        } else if !words.is_empty() && !words.ends_with('-') {
            words.push('-');
        }
    }
    words.truncate(SLUG_WORDS_MAX);
    let words = words.trim_end_matches('-');
    let words = if words.is_empty() { "post" } else { words };
    format!("{words}-{}", base36(id))
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).expect("ASCII digits")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_pages_cover_the_queue_and_keep_the_return_path_local() {
        for v in [
            None,
            Some("0"),
            Some("-1"),
            Some("4294967296"),
            Some("26"),
            Some("/other"),
        ] {
            assert_eq!(review_url(review_page(v)).as_str(), "/review");
        }
        assert_eq!(
            review_url(review_page(Some("25"))).as_str(),
            "/review?page=25"
        );
        assert!(REVIEW_PAGES * REVIEW_SIZE >= ALL_DRAFTS_MAX);
    }

    #[test]
    fn a_slug_is_the_title_in_ascii_words_and_the_id() {
        assert_eq!(slug("Notes on Caching", 35), "notes-on-caching-z");
        assert_eq!(
            slug("  Why \"same origin\" matters -- for GET APIs!", 36),
            "why-same-origin-matters-for-get-apis-10"
        );
        // Nothing ASCII in the title
        assert_eq!(slug("キャッシュのメモ", 0), "post-0");
        // Two posts with the same title differ by their IDs
        assert_ne!(slug("Same", 1_000_001), slug("Same", 1_000_002));
        // The words are cut, and never end with a "-" before the ID
        let long = slug(&"word ".repeat(40), 7);
        assert!(
            long.len() <= SLUG_WORDS_MAX + 2 && !long.contains("--") && long.ends_with("-7"),
            "{long}"
        );
        // The largest ID a draft can have (53 bits)
        assert_eq!(slug("x", (1u64 << 53) - 1), "x-2gosa7pa2gv");
        // Only characters a URL path takes as they are
        assert!(slug("A/b?c#d%e é", 9)
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    }

    fn encode(v: &str) -> String {
        v.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }

    fn read(
        title: &str,
        summary: &str,
        body: &str,
        tags: &str,
    ) -> Result<PostInput, hermet::FormState> {
        let sent = format!(
            "title={}&summary={}&body={}&tags={}",
            encode(title),
            encode(summary),
            encode(body),
            encode(tags)
        );
        hermet::FormData::parse(&sent)
            .unwrap()
            .read::<PostInput>()
            .unwrap()
            .map_err(|state| state.worded(wording))
    }

    #[test]
    fn a_valid_input_becomes_a_draft_with_canonical_tags() {
        let input = read(
            "Caching pages",
            "How pages are cached.",
            "First paragraph.\n\nSecond.",
            "cache, purge",
        )
        .unwrap();
        assert_eq!(tags_refused(&input.tags), None);
        let d = input.draft();
        assert_eq!(
            (d.title.as_str(), d.tags.as_str()),
            ("Caching pages", "cache,purge")
        );
        // Tags are optional
        assert_eq!(read("t", "s", "b", "").unwrap().draft().tags, "");
    }

    #[test]
    fn a_title_of_spaces_is_blank_and_the_rest_is_untouched() {
        // The HTML's required lets "   " through; the body arrives with \r\n
        let state = read("   ", "Summary", "line one\r\nline two", "").unwrap_err();
        assert_eq!(
            (
                state.message("title"),
                state.message("summary"),
                state.message("body")
            ),
            (
                Some("Write something here: spaces alone do not count."),
                None,
                None
            )
        );
        assert_eq!(state.error_id("title"), "post-title-error");
        assert_eq!(
            read("t", "s", "line one\r\nline two", "").unwrap().body,
            "line one\nline two"
        );
    }

    #[test]
    fn limits_are_counted_in_characters_japanese_included() {
        let at = |n: usize| "あ".repeat(n);
        assert!(read(&at(TITLE_MAX), &at(SUMMARY_MAX), &at(BODY_MAX), "").is_ok());
        let state = read(
            &at(TITLE_MAX + 1),
            &at(SUMMARY_MAX + 1),
            &at(BODY_MAX + 1),
            "",
        )
        .unwrap_err();
        assert_eq!(
            state.message("title"),
            Some("Too long: at most 120 characters.")
        );
        assert_eq!(
            state.message("summary"),
            Some("Too long: at most 300 characters.")
        );
        assert_eq!(
            state.message("body"),
            Some("Too long: at most 5000 characters.")
        );
        // \r\n counts as one character, as the textarea's own maxlength counts it
        assert!(read("t", "s", &format!("{}\r\ny", "x".repeat(BODY_MAX - 1)), "").is_err());
        assert!(read("t", "s", &format!("{}\r\ny", "x".repeat(BODY_MAX - 2)), "").is_ok());
    }

    #[test]
    fn the_rules_hold_the_limits_and_the_forms_maxlength() {
        let rules = include_str!("post.rs");
        let html = include_str!("components/post_form.html");
        for (field, max) in [
            ("title", TITLE_MAX),
            ("summary", SUMMARY_MAX),
            ("body", BODY_MAX),
        ] {
            assert!(
                rules.contains(&format!("#[field(required, max = {max})]\n    pub {field}")),
                "{field}: the rule"
            );
            assert!(
                html.contains(&format!("name=\"{field}\""))
                    && html.contains(&format!("maxlength=\"{max}\"")),
                "{field}: the maxlength"
            );
        }
    }

    #[test]
    fn tags_are_checked_not_repaired() {
        assert!(tags_refused("cache, Get API")
            .unwrap()
            .starts_with("A tag is lowercase"));
        assert_eq!(
            tags_refused("a,b,c,d,e,f").as_deref(),
            Some("Too many tags: at most 5.")
        );
        assert_eq!(tags_refused("a,b,c,d,e"), None);
        assert_eq!(
            read("t", "s", "b", "cache,,cache, ").unwrap().draft().tags,
            "cache"
        );
    }

    #[test]
    fn the_limit_that_stopped_a_save() {
        assert!(limit_message(OWN_DRAFTS_MAX).starts_with("You already have 5 drafts"));
        assert!(limit_message(1).starts_with("This demo holds at most 500 drafts"));
    }
}
