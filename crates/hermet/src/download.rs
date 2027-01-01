//! Non-HTML text that is the same for everyone (`robots.txt`, `sitemap.xml`, RSS, public JSON; plan 12.1, stage 2 of D32).
//! It also runs outside Workers, so it is tested natively.

/// The text types that can be returned (allow list). Types not listed here (`text/html`, `text/css`, `text/xml`, `application/xhtml+xml`,
/// `image/svg+xml`, JS, etc.) cannot be returned, because a browser could run them as same-site documents, styles, or scripts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// `text/plain` (`robots.txt` etc.)
    Plain,
    /// `application/xml` (`sitemap.xml` etc.)
    Xml,
    /// `application/rss+xml`
    Rss,
    /// `application/atom+xml`
    Atom,
    /// `application/json`
    Json,
}

const KINDS: [TextKind; 5] = [
    TextKind::Plain,
    TextKind::Xml,
    TextKind::Rss,
    TextKind::Atom,
    TextKind::Json,
];

impl TextKind {
    pub fn content_type(self) -> &'static str {
        match self {
            TextKind::Plain => "text/plain; charset=utf-8",
            TextKind::Xml => "application/xml; charset=utf-8",
            TextKind::Rss => "application/rss+xml; charset=utf-8",
            TextKind::Atom => "application/atom+xml; charset=utf-8",
            TextKind::Json => "application/json",
        }
    }

    /// Whether the Content-Type set by the Shared Renderer is exactly one on the allow list. The Gate does not return it otherwise.
    pub fn from_content_type(content_type: &str) -> Option<TextKind> {
        KINDS.into_iter().find(|k| k.content_type() == content_type)
    }
}

/// The CSP always added to public text responses. XML opened directly in a browser becomes a document, and a
/// `<script xmlns="http://www.w3.org/1999/xhtml">` inside it could run. `default-src 'none'` stops loading, and
/// `sandbox` puts the document in an opaque origin (scripts, forms, and popups are stopped too).
/// RSS readers and crawlers ignore CSP, so they are unaffected. It is added to every type, not chosen per type.
pub const TEXT_CSP: &str = "default-src 'none'; sandbox";

/// Public text. Holds only the type and the content. Hermet decides the headers (site code cannot set them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub(crate) kind: TextKind,
    pub(crate) body: String,
}

impl Text {
    pub fn plain(body: impl Into<String>) -> Text {
        Text {
            kind: TextKind::Plain,
            body: body.into(),
        }
    }
    /// XML. When inserting values, use `hermet::escape_text` for element content and `hermet::escape_attr` for attribute values
    /// (the same replacements as HTML have the same meaning in XML).
    pub fn xml(body: impl Into<String>) -> Text {
        Text {
            kind: TextKind::Xml,
            body: body.into(),
        }
    }
    pub fn rss(body: impl Into<String>) -> Text {
        Text {
            kind: TextKind::Rss,
            body: body.into(),
        }
    }
    pub fn atom(body: impl Into<String>) -> Text {
        Text {
            kind: TextKind::Atom,
            body: body.into(),
        }
    }
    pub fn kind(&self) -> TextKind {
        self.kind
    }
    pub fn body(&self) -> &str {
        &self.body
    }
}

/// Per-user file types (allow list; plan 12.1, stage 3 of D32). No HTML, CSS, SVG, JS, or XML
/// (they could run as same-site documents, styles, or scripts).
///
/// Kinds may be added later, so a `match` on it in a site needs a `_ =>` arm (`#[non_exhaustive]`). With that arm, a
/// kind added to the list does not stop the site from compiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileKind {
    Mpeg,
    Ogg,
    Wav,
    Png,
    Jpeg,
    Webp,
    Avif,
    Gif,
    Pdf,
    Csv,
    Json,
    Zip,
    /// An Excel workbook (`.xlsx`). A zip inside; the macro-enabled form (`.xlsm`) is not on the list.
    Xlsx,
    /// A Word document (`.docx`). A zip inside; the macro-enabled form (`.docm`) is not on the list.
    Docx,
    OctetStream,
}

const FILE_KINDS: [FileKind; 15] = [
    FileKind::Mpeg,
    FileKind::Ogg,
    FileKind::Wav,
    FileKind::Png,
    FileKind::Jpeg,
    FileKind::Webp,
    FileKind::Avif,
    FileKind::Gif,
    FileKind::Pdf,
    FileKind::Csv,
    FileKind::Json,
    FileKind::Zip,
    FileKind::Xlsx,
    FileKind::Docx,
    FileKind::OctetStream,
];

/// How long the browser may keep a file that is the same for everyone (a `File` of `Api::get(shared(…), …)`) (seconds). The shorter of the Shared Renderer cache TTL and 1 hour.
/// When the file at a URL is replaced, purge only affects the Shared Renderer cache; what already reached the browser is used for up to this long.
pub const PUBLIC_FILE_BROWSER_MAX_AGE: u64 = 3600;

/// Derives the browser Cache-Control from the Shared Renderer's Cache-Control (`public, max-age=N`). `no-store` stays
/// `no-store` (the original an image route sends in place of an image). `no-cache` if N cannot be read.
///
/// `age_secs` is the number of seconds since the Shared Renderer produced the response (time it sat in the cache). The browser gets the shorter of
/// the **remaining time** of the Shared Renderer cache and 1 hour, so the browser never keeps an old version past the Shared Renderer's expiry
/// (fixed 2026-11-20 after a review comment. Before, the original TTL was passed as is, so a version received just before expiry stayed for another full TTL).
pub fn public_file_browser_cache(
    shared_renderer_cache_control: Option<&str>,
    age_secs: u64,
) -> String {
    if shared_renderer_cache_control.is_some_and(|cc| {
        cc.split(',')
            .any(|d| d.trim().eq_ignore_ascii_case("no-store"))
    }) {
        return "no-store".to_string();
    }
    let n = shared_renderer_cache_control.and_then(|cc| {
        cc.split(',')
            .map(str::trim)
            .find_map(|d| d.strip_prefix("max-age=")?.parse::<u64>().ok())
    });
    match n.map(|n| n.saturating_sub(age_secs)) {
        Some(left) if left > 0 => {
            format!("public, max-age={}", left.min(PUBLIC_FILE_BROWSER_MAX_AGE))
        }
        _ => "no-cache".to_string(),
    }
}

/// Seconds since the Shared Renderer produced the response. The larger of the cache `Age` and the creation time the Shared Renderer set (milliseconds) (never underestimated).
/// 0 if neither is present (the Shared Renderer just produced it).
pub fn shared_renderer_age_secs(
    age_header: Option<&str>,
    made_at_ms: Option<&str>,
    now_ms: u64,
) -> u64 {
    let age = age_header
        .and_then(|a| a.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let since = made_at_ms
        .and_then(|t| t.trim().parse::<u64>().ok())
        .map_or(0, |t| now_ms.saturating_sub(t) / 1000);
    age.max(since)
}

/// Whether the method may use Range. HTTP defines Range handling only for GET; a Range on HEAD and others is ignored
/// (RFC 9110 §14.2. Fixed 2026-11-20 after a review comment. Before, it applied to HEAD too and returned the fragment size or 416).
pub fn range_for_method(is_get: bool, range: Option<String>) -> Option<String> {
    range.filter(|_| is_get)
}

/// Whether the Range may be passed to the Shared Renderer (a single `bytes=…` range). Multiple ranges are not passed, because the cache would answer with `multipart/byteranges`.
pub fn single_range(range: Option<String>) -> Option<String> {
    range.filter(|r| r.trim().starts_with("bytes=") && !r.contains(','))
}

impl FileKind {
    /// Whether the Content-Type set by the Shared Renderer is exactly one on the allow list.
    pub fn from_content_type(content_type: &str) -> Option<FileKind> {
        FILE_KINDS
            .into_iter()
            .find(|k| k.content_type() == content_type)
    }

    pub fn content_type(self) -> &'static str {
        match self {
            FileKind::Mpeg => "audio/mpeg",
            FileKind::Ogg => "audio/ogg",
            FileKind::Wav => "audio/wav",
            FileKind::Png => "image/png",
            FileKind::Jpeg => "image/jpeg",
            FileKind::Webp => "image/webp",
            FileKind::Avif => "image/avif",
            FileKind::Gif => "image/gif",
            FileKind::Pdf => "application/pdf",
            FileKind::Csv => "text/csv; charset=utf-8",
            FileKind::Json => "application/json",
            FileKind::Zip => "application/zip",
            FileKind::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            FileKind::Docx => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            FileKind::OctetStream => "application/octet-stream",
        }
    }

    /// Things used inside a page (<audio>, <img>) are inline. Everything else is a file to save (attachment).
    /// PDFs are attachments too (not opened as a document in the browser's viewer).
    pub fn inline_by_default(self) -> bool {
        matches!(
            self,
            FileKind::Mpeg
                | FileKind::Ogg
                | FileKind::Wav
                | FileKind::Png
                | FileKind::Jpeg
                | FileKind::Webp
                | FileKind::Avif
                | FileKind::Gif
        )
    }
}

/// How to handle the request's Range (RFC 9110 14.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// Return everything with 200 (no Range, unreadable, multiple ranges)
    Full,
    /// Return `start..=end` with 206
    Part { start: u64, end: u64 },
    /// The range is outside the file. 416 and `Content-Range: bytes */size`
    Unsatisfiable,
}

/// A Range read before the size is known (`bytes=a-b`, `bytes=a-`, `bytes=-n`). The range is passed to R2 in this form, and
/// the size and the range actually read are learned from the result (a single read, and no mismatch from the file being replaced
/// between checking the size and reading. 2026-11-20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeRequest {
    /// Return everything with 200 (no Range, unreadable, multiple ranges, start after end)
    Full,
    /// From `start` to the end
    From { start: u64 },
    /// `start..=end` (up to the end of the file if `end` is past it)
    Span { start: u64, end: u64 },
    /// The last `n` bytes (everything if larger than the file)
    Suffix { n: u64 },
    /// Out of range regardless of size (`bytes=-0`, a start that a JavaScript number cannot represent exactly)
    Unsatisfiable,
}

/// The largest integer a JavaScript number represents exactly (2^53 − 1). Positions and lengths passed to R2 stay at or below this (workers-rs panics above it).
/// Far larger than the R2 object limit (about 5 TiB).
pub const RANGE_NUMBER_MAX: u64 = (1 << 53) - 1;

/// Parses the Range header. If there is not exactly one range, or the syntax cannot be read, Range is ignored and everything is returned (the spec allows this).
pub fn range_request(header: Option<&str>) -> RangeRequest {
    use RangeRequest::*;
    let Some(spec) = header.map(str::trim).and_then(|h| h.strip_prefix("bytes=")) else {
        return Full;
    };
    if spec.contains(',') {
        return Full;
    }
    let Some((a, b)) = spec.trim().split_once('-') else {
        return Full;
    };
    let num = |s: &str| {
        if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
            s.parse::<u64>().ok()
        } else {
            None
        }
    };
    match (a.trim(), b.trim()) {
        ("", n) => match num(n) {
            Some(0) => Unsatisfiable,
            Some(n) => Suffix {
                n: n.min(RANGE_NUMBER_MAX),
            },
            None => Full,
        },
        (s, "") => match num(s) {
            Some(s) if s > RANGE_NUMBER_MAX => Unsatisfiable,
            Some(s) => From { start: s },
            None => Full,
        },
        (s, e) => match (num(s), num(e)) {
            (Some(s), Some(e)) if s > e => Full,
            (Some(s), Some(_)) if s > RANGE_NUMBER_MAX => Unsatisfiable,
            (Some(s), Some(e)) if e >= RANGE_NUMBER_MAX => From { start: s },
            (Some(s), Some(e)) => Span { start: s, end: e },
            _ => Full,
        },
    }
}

impl RangeRequest {
    /// The actual range when the size is known.
    pub fn resolve(self, size: u64) -> ByteRange {
        match self {
            RangeRequest::Full => ByteRange::Full,
            RangeRequest::Unsatisfiable => ByteRange::Unsatisfiable,
            RangeRequest::Suffix { .. } if size == 0 => ByteRange::Unsatisfiable,
            RangeRequest::Suffix { n } => ByteRange::Part {
                start: size.saturating_sub(n),
                end: size - 1,
            },
            RangeRequest::From { start } | RangeRequest::Span { start, .. } if start >= size => {
                ByteRange::Unsatisfiable
            }
            RangeRequest::From { start } => ByteRange::Part {
                start,
                end: size - 1,
            },
            RangeRequest::Span { start, end } => ByteRange::Part {
                start,
                end: end.min(size - 1),
            },
        }
    }
}

/// Computes the actual range from the Range header and the size (`range_request` and `resolve`).
pub fn parse_range(header: Option<&str>, size: u64) -> ByteRange {
    range_request(header).resolve(size)
}

/// A Range with `If-Range` is not used (the whole file is returned with 200). `If-Range` means "the rest if it is still this version, everything if it changed",
/// but no ETag or Last-Modified is sent yet, so there is no way to tell whether it is the same version. Returning the rest without that check
/// would mix a fragment of the replaced file in as the continuation of the old version (decided 2026-11-20 after a review comment).
pub fn usable_range(range: Option<String>, if_range: Option<&str>) -> Option<String> {
    if if_range.is_some() {
        None
    } else {
        range
    }
}

/// `Content-Disposition`. The name is given both as `filename` with only safe ASCII characters and as UTF-8 `filename*`.
pub fn content_disposition(inline: bool, filename: Option<&str>) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let Some(name) = filename.filter(|n| !n.is_empty()) else {
        return kind.to_string();
    };
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._- ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_content_types() {
        for k in KINDS {
            assert_eq!(TextKind::from_content_type(k.content_type()), Some(k));
        }
        for bad in [
            "text/html; charset=utf-8",
            "text/css",
            "text/xml",
            "application/xhtml+xml",
            "image/svg+xml",
            "text/javascript",
            "application/xml",
            "APPLICATION/XML; charset=utf-8",
            "application/xml; charset=utf-8; x=1",
            "",
        ] {
            assert_eq!(TextKind::from_content_type(bad), None, "{bad}");
        }
        assert_eq!(Text::xml("<a/>").kind(), TextKind::Xml);
    }

    #[test]
    fn ranges() {
        use ByteRange::*;
        let n = 1000;
        for (h, want) in [
            (None, Full),
            (Some("bytes=0-"), Part { start: 0, end: 999 }),
            (Some("bytes=0-99"), Part { start: 0, end: 99 }),
            (
                Some("bytes=900-2000"),
                Part {
                    start: 900,
                    end: 999,
                },
            ),
            (
                Some("bytes=-100"),
                Part {
                    start: 900,
                    end: 999,
                },
            ),
            (Some("bytes=-5000"), Part { start: 0, end: 999 }),
            (
                Some("bytes=999-"),
                Part {
                    start: 999,
                    end: 999,
                },
            ),
            (Some("bytes=1000-"), Unsatisfiable),
            (Some("bytes=1000-1001"), Unsatisfiable),
            (Some("bytes=-0"), Unsatisfiable),
            (Some("bytes=5-1"), Full),
            (Some("bytes=0-1,5-9"), Full),
            (Some("bytes=a-b"), Full),
            (Some("items=0-1"), Full),
            (Some("bytes=-"), Full),
            (Some("bytes=+1-2"), Full),
        ] {
            assert_eq!(parse_range(h, n), want, "{h:?}");
        }
        // Forms before the size is known. Numbers too large to pass to R2 become out of range or "to the end", without a panic
        use super::{range_request, RangeRequest as R, RANGE_NUMBER_MAX as MAX};
        assert_eq!(
            range_request(Some("bytes=0-99")),
            R::Span { start: 0, end: 99 }
        );
        assert_eq!(range_request(Some("bytes=5-")), R::From { start: 5 });
        assert_eq!(range_request(Some("bytes=-100")), R::Suffix { n: 100 });
        assert_eq!(range_request(Some("bytes=-0")), R::Unsatisfiable);
        assert_eq!(range_request(Some("bytes=9-3")), R::Full);
        assert_eq!(range_request(Some("bytes=0-1,5-9")), R::Full);
        assert_eq!(range_request(None), R::Full);
        assert_eq!(
            range_request(Some("bytes=18446744073709551615-")),
            R::Unsatisfiable
        );
        assert_eq!(
            range_request(Some("bytes=9007199254740992-9007199254740993")),
            R::Unsatisfiable
        );
        assert_eq!(
            range_request(Some("bytes=5-18446744073709551615")),
            R::From { start: 5 }
        );
        assert_eq!(
            range_request(Some("bytes=-18446744073709551615")),
            R::Suffix { n: MAX }
        );
        assert_eq!(
            range_request(Some("bytes=99999999999999999999999-")),
            R::Full,
            "a number that does not fit in u64 is unreadable syntax"
        );
        assert_eq!(
            R::Suffix { n: MAX }.resolve(1000),
            Part { start: 0, end: 999 }
        );
        assert_eq!(parse_range(Some("bytes=0-"), 0), Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-10"), 0), Unsatisfiable);
    }

    #[test]
    fn public_file_helpers() {
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=86400"), 0),
            "public, max-age=3600"
        );
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=300"), 0),
            "public, max-age=300"
        );
        assert_eq!(public_file_browser_cache(Some("no-cache"), 0), "no-cache");
        assert_eq!(public_file_browser_cache(Some("no-store"), 0), "no-store");
        assert_eq!(
            public_file_browser_cache(Some("private, no-store"), 0),
            "no-store"
        );
        assert_eq!(public_file_browser_cache(None, 0), "no-cache");
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=0"), 0),
            "no-cache"
        );
        // Up to the remaining time of the Shared Renderer cache
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=300"), 299),
            "public, max-age=1"
        );
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=300"), 300),
            "no-cache"
        );
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=300"), 9999),
            "no-cache"
        );
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=86400"), 84000),
            "public, max-age=2400"
        );
        assert_eq!(
            public_file_browser_cache(Some("public, max-age=86400"), 1000),
            "public, max-age=3600"
        );
        assert_eq!(shared_renderer_age_secs(None, None, 1_000_000), 0);
        assert_eq!(shared_renderer_age_secs(Some("42"), None, 1_000_000), 42);
        assert_eq!(
            shared_renderer_age_secs(None, Some("990000"), 1_000_000),
            10
        );
        assert_eq!(
            shared_renderer_age_secs(Some("5"), Some("990000"), 1_000_000),
            10
        );
        assert_eq!(
            shared_renderer_age_secs(Some("30"), Some("990000"), 1_000_000),
            30
        );
        assert_eq!(
            shared_renderer_age_secs(Some("x"), Some("2000000"), 1_000_000),
            0
        );
        assert_eq!(
            range_for_method(true, Some("bytes=0-9".into())),
            Some("bytes=0-9".into())
        );
        assert_eq!(range_for_method(false, Some("bytes=0-9".into())), None);
        assert_eq!(
            single_range(Some("bytes=0-99".into())),
            Some("bytes=0-99".into())
        );
        assert_eq!(single_range(Some("bytes=0-1,5-9".into())), None);
        assert_eq!(single_range(Some("items=0-1".into())), None);
        assert_eq!(single_range(None), None);
        for k in FILE_KINDS {
            assert_eq!(FileKind::from_content_type(k.content_type()), Some(k));
        }
        assert_eq!(
            FileKind::from_content_type("text/html; charset=utf-8"),
            None
        );
        assert_eq!(
            FileKind::from_content_type("multipart/byteranges; boundary=x"),
            None
        );
    }

    #[test]
    fn if_range_drops_the_range() {
        assert_eq!(
            usable_range(Some("bytes=0-9".into()), None),
            Some("bytes=0-9".into())
        );
        assert_eq!(
            usable_range(Some("bytes=0-9".into()), Some("\"abc\"")),
            None
        );
        assert_eq!(
            usable_range(
                Some("bytes=0-9".into()),
                Some("Wed, 21 Oct 2015 07:28:00 GMT")
            ),
            None
        );
        assert_eq!(usable_range(None, Some("\"abc\"")), None);
    }

    #[test]
    fn dispositions_and_kinds() {
        assert_eq!(content_disposition(true, None), "inline");
        assert_eq!(
            content_disposition(false, Some("memo.csv")),
            "attachment; filename=\"memo.csv\"; filename*=UTF-8''memo.csv"
        );
        let jp = content_disposition(false, Some("憲法\"x\r\n.csv"));
        assert!(
            jp.starts_with("attachment; filename=\"")
                && !jp.contains('\r')
                && !jp.contains('\n')
                && jp.matches('"').count() == 2,
            "{jp}"
        );
        assert!(
            jp.contains("filename*=UTF-8''%E6%86%B2%E6%B3%95%22x%0D%0A.csv"),
            "{jp}"
        );
        assert!(
            FileKind::Mpeg.inline_by_default()
                && !FileKind::Pdf.inline_by_default()
                && !FileKind::Csv.inline_by_default()
        );
        // No kind of the list has a type a browser could run as a document, a style or a script. The check runs over
        // the whole list, so a kind added later is seen by it
        for k in FILE_KINDS {
            let ct = k.content_type();
            // "openxmlformats" has "xml" in its name and is not XML: the body is a zip, which a browser does not open as a document
            let office = matches!(k, FileKind::Xlsx | FileKind::Docx);
            assert!(office || !ct.contains("xml"), "{ct}");
            assert!(
                !ct.contains("html")
                    && !ct.contains("javascript")
                    && !ct.contains("css")
                    && !ct.contains("svg"),
                "{ct}"
            );
        }
        // Office files: their own types, and files to save
        assert_eq!(
            FileKind::Xlsx.content_type(),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
        assert_eq!(
            FileKind::Docx.content_type(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert!(!FileKind::Xlsx.inline_by_default() && !FileKind::Docx.inline_by_default());
    }
}
