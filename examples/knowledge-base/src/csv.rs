//! The CSV of a user's posts, as plain Rust (tested natively). RFC 4180: comma-separated, CRLF line ends, a field in
//! double quotes when it holds a comma, a quote or a line break (a quote inside is doubled). UTF-8, without a BOM.
//!
//! A field that a spreadsheet would read as a formula (starting with `=`, `+`, `-`, `@`, a tab or a carriage return) gets
//! a leading `'`, so opening the file cannot run anything a post's title holds.

/// One post as it goes into the file
pub struct Row<'a> {
    pub id: i64,
    pub title: &'a str,
    pub status: &'a str,
    /// The article's address once it is published
    pub url: Option<&'a str>,
    pub updated_at: &'a str,
}

pub const HEADER: &str = "id,title,status,url,updated_at";

/// The file: the header line, then one line per row, each ending with CRLF
pub fn file(rows: &[Row]) -> String {
    let mut out = String::from(HEADER);
    out.push_str("\r\n");
    for r in rows {
        let fields = [
            r.id.to_string(),
            field(r.title),
            field(r.status),
            field(r.url.unwrap_or("")),
            field(r.updated_at),
        ];
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    }
    out
}

/// One field: guarded against formulas, then quoted if needed
pub fn field(value: &str) -> String {
    let guarded = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if guarded.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_fields_stay_as_they_are() {
        assert_eq!(field("Caching pages"), "Caching pages");
        assert_eq!(field(""), "");
    }

    #[test]
    fn commas_quotes_and_line_breaks_are_quoted() {
        assert_eq!(field("a, b"), "\"a, b\"");
        assert_eq!(field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(field("two\nlines"), "\"two\nlines\"");
    }

    #[test]
    fn what_a_spreadsheet_would_run_gets_a_leading_quote() {
        assert_eq!(field("=1+1"), "'=1+1");
        assert_eq!(field("+1"), "'+1");
        assert_eq!(field("-2"), "'-2");
        assert_eq!(field("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(
            field("=HYPERLINK(\"x\",\"y\")"),
            "\"'=HYPERLINK(\"\"x\"\",\"\"y\"\")\""
        );
    }

    #[test]
    fn the_file_has_a_header_and_crlf_lines() {
        let rows = [
            Row {
                id: 1,
                title: "Caching pages",
                status: "published",
                url: Some("/articles/caching-pages"),
                updated_at: "2026-11-20",
            },
            Row {
                id: 2,
                title: "Draft, unfinished",
                status: "draft",
                url: None,
                updated_at: "2026-11-21",
            },
        ];
        assert_eq!(
            file(&rows),
            "id,title,status,url,updated_at\r\n1,Caching pages,published,/articles/caching-pages,2026-11-20\r\n2,\"Draft, unfinished\",draft,,2026-11-21\r\n"
        );
        assert_eq!(file(&[]), "id,title,status,url,updated_at\r\n");
    }
}
