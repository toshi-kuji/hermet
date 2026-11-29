//! A post's input, as plain Rust (tested natively): what a draft may hold and what is wrong with an input.
//!
//! Only an input that passes `check` becomes a draft. For one that does not, the form's handler shows the posting page
//! again with the input and the reasons (422); see `src/api/posting.rs`.

use crate::tags;

pub const TITLE_MAX: usize = 120;
pub const SUMMARY_MAX: usize = 300;
pub const BODY_MAX: usize = 5000;
pub const TAGS_MAX: usize = 5;
/// Posts one author may have that are not published yet (submitted; the sample drafts count too)
pub const OWN_DRAFTS_MAX: u32 = 5;
/// Posts the whole site holds that are not published yet
pub const ALL_DRAFTS_MAX: u32 = 500;
/// The longest slug before its ID (see `slug`)
pub const SLUG_WORDS_MAX: usize = 60;
/// The fields as they arrived, with line ends as `\n` (browsers send `\r\n` from a textarea) and the ends trimmed
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Input {
    pub title: String,
    pub summary: String,
    pub body: String,
    pub tags: String,
}

impl Input {
    pub fn new(title: &str, summary: &str, body: &str, tags: &str) -> Input {
        let clean = |s: &str| s.replace("\r\n", "\n").trim().to_string();
        Input { title: clean(title), summary: clean(summary), body: clean(body), tags: clean(tags) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Nothing but spaces (the HTML's `required` lets that through)
    Blank,
    TooLong,
    /// More than `TAGS_MAX` tags
    TooMany,
    /// A tag that is not lowercase letters, digits and hyphens
    Invalid,
    /// The author already has `OWN_DRAFTS_MAX` drafts
    OwnLimit,
    /// The site already holds `ALL_DRAFTS_MAX` drafts
    AllLimit,
}

/// What is wrong, per field; `form` is a reason that is not about one field (a limit on the number of drafts)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Errors {
    pub title: Option<Reason>,
    pub summary: Option<Reason>,
    pub body: Option<Reason>,
    pub tags: Option<Reason>,
    pub form: Option<Reason>,
}

impl Errors {
    pub fn any(&self) -> bool {
        self.fields().iter().any(|(_, r)| r.is_some())
    }

    fn fields(&self) -> [(&'static str, Option<Reason>); 5] {
        [("title", self.title), ("summary", self.summary), ("body", self.body), ("tags", self.tags), ("form", self.form)]
    }
}

/// A checked input: what a draft row holds. `tags` is in the column's one form (`tags::canonical`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub body: String,
    pub tags: String,
}

fn text(value: &str, max: usize) -> Option<Reason> {
    if value.is_empty() {
        Some(Reason::Blank)
    } else if value.chars().count() > max {
        Some(Reason::TooLong)
    } else {
        None
    }
}

/// Lengths are counted in characters. Tags are optional; each piece between commas must be a tag (it is not repaired).
pub fn check(input: &Input) -> Result<Draft, Errors> {
    let pieces: Vec<&str> = input.tags.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let tags_error = if pieces.iter().any(|t| !tags::valid_tag(t)) {
        Some(Reason::Invalid)
    } else if pieces.len() > TAGS_MAX {
        Some(Reason::TooMany)
    } else {
        None
    };
    let errors = Errors { title: text(&input.title, TITLE_MAX), summary: text(&input.summary, SUMMARY_MAX), body: text(&input.body, BODY_MAX), tags: tags_error, form: None };
    if errors.any() {
        return Err(errors);
    }
    Ok(Draft { title: input.title.clone(), summary: input.summary.clone(), body: input.body.clone(), tags: tags::canonical(&input.tags) })
}

/// What the author is told about a field (or about the form)
pub fn message(field: &str, reason: Reason) -> String {
    let max = match field {
        "title" => TITLE_MAX,
        "summary" => SUMMARY_MAX,
        _ => BODY_MAX,
    };
    match reason {
        Reason::Blank => "Write something here: spaces alone do not count.".to_string(),
        Reason::TooLong => format!("Too long: at most {max} characters."),
        Reason::TooMany => format!("Too many tags: at most {TAGS_MAX}."),
        Reason::Invalid => "A tag is lowercase letters, digits and hyphens, with commas between tags (for example: cache, get-api).".to_string(),
        Reason::OwnLimit => format!("You already have {OWN_DRAFTS_MAX} drafts, the most one author can keep in this demo. Your text is below, not saved."),
        Reason::AllLimit => format!("This demo holds at most {ALL_DRAFTS_MAX} drafts and is full right now. Your text is below, not saved."),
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
    fn a_slug_is_the_title_in_ascii_words_and_the_id() {
        assert_eq!(slug("Notes on Caching", 35), "notes-on-caching-z");
        assert_eq!(slug("  Why \"same origin\" matters -- for GET APIs!", 36), "why-same-origin-matters-for-get-apis-10");
        // Nothing ASCII in the title
        assert_eq!(slug("キャッシュのメモ", 0), "post-0");
        // Two posts with the same title differ by their IDs
        assert_ne!(slug("Same", 1_000_001), slug("Same", 1_000_002));
        // The words are cut, and never end with a "-" before the ID
        let long = slug(&"word ".repeat(40), 7);
        assert!(long.len() <= SLUG_WORDS_MAX + 2 && !long.contains("--") && long.ends_with("-7"), "{long}");
        // The largest ID a draft can have (53 bits)
        assert_eq!(slug("x", (1u64 << 53) - 1), "x-2gosa7pa2gv");
        // Only characters a URL path takes as they are
        assert!(slug("A/b?c#d%e é", 9).bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    }

    fn input() -> Input {
        Input::new("Caching pages", "How pages are cached.", "First paragraph.\n\nSecond.", "cache, purge")
    }

    #[test]
    fn a_valid_input_becomes_a_draft_with_canonical_tags() {
        let d = check(&input()).unwrap();
        assert_eq!((d.title.as_str(), d.tags.as_str()), ("Caching pages", "cache,purge"));
        // Tags are optional
        assert_eq!(check(&Input { tags: String::new(), ..input() }).unwrap().tags, "");
    }

    #[test]
    fn a_title_of_spaces_is_blank_and_the_rest_is_untouched() {
        // The HTML's required lets "   " through; the body arrives with \r\n
        let i = Input::new("   ", "Summary", "line one\r\nline two", "");
        assert_eq!(i.body, "line one\nline two");
        let e = check(&i).unwrap_err();
        assert_eq!(e, Errors { title: Some(Reason::Blank), ..Errors::default() });
    }

    #[test]
    fn limits_are_counted_in_characters_japanese_included() {
        let at = |n: usize| "あ".repeat(n);
        assert!(check(&Input { title: at(TITLE_MAX), summary: at(SUMMARY_MAX), body: at(BODY_MAX), ..input() }).is_ok());
        let e = check(&Input { title: at(TITLE_MAX + 1), summary: at(SUMMARY_MAX + 1), body: at(BODY_MAX + 1), ..input() }).unwrap_err();
        assert_eq!((e.title, e.summary, e.body), (Some(Reason::TooLong), Some(Reason::TooLong), Some(Reason::TooLong)));
        // \r\n counts as one character, as the textarea's own maxlength counts it
        let lines = format!("{}\r\n", "x".repeat(BODY_MAX - 1));
        assert!(check(&Input::new("t", "s", &format!("{lines}y"), "")).is_err());
        assert!(check(&Input::new("t", "s", &format!("{}\r\ny", "x".repeat(BODY_MAX - 2)), "")).is_ok());
    }

    #[test]
    fn tags_are_checked_not_repaired() {
        let with = |tags: &str| check(&Input { tags: tags.to_string(), ..input() });
        assert_eq!(with("cache, Get API").unwrap_err().tags, Some(Reason::Invalid));
        assert_eq!(with("a,b,c,d,e,f").unwrap_err().tags, Some(Reason::TooMany));
        assert_eq!(with("a,b,c,d,e").unwrap().tags, "a,b,c,d,e");
        assert_eq!(with("cache,,cache, ").unwrap().tags, "cache");
    }
}
