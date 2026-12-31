//! The keyword search, as plain Rust (tested natively): how `?q=` becomes the SQL that `GET /api/search` runs on the
//! site's database. The SQL text depends only on how many words there are; every word goes in as a bound value.

/// At most this many characters of the query are used
pub const QUERY_MAX: usize = 100;
/// At most this many words: the rest are ignored
pub const WORDS_MAX: usize = 5;
/// At most this many results
pub const RESULTS_MAX: u32 = 20;

/// The words of a query: split on whitespace, at most `WORDS_MAX` of them, from the first `QUERY_MAX` characters.
/// An empty or all-space query has no words (the API then answers with no results, not an error).
pub fn words(query: &str) -> Vec<String> {
    let head: String = query.chars().take(QUERY_MAX).collect();
    head.split_whitespace()
        .take(WORDS_MAX)
        .map(str::to_string)
        .collect()
}

/// A `LIKE` pattern that matches the word anywhere, with `\` as the escape character: `%` and `_` in the word match
/// themselves, not any text.
pub fn like_pattern(word: &str) -> String {
    let mut p = String::with_capacity(word.len() + 2);
    p.push('%');
    for c in word.chars() {
        if matches!(c, '%' | '_' | '\\') {
            p.push('\\');
        }
        p.push(c);
    }
    p.push('%');
    p
}

/// The SQL for `n` words (n ≥ 1): an article matches when every word is in its title, summary, body or tags
/// (SQLite's `LIKE` ignores case for ASCII letters). Parameters `?1`…`?n` are the words' patterns.
pub fn sql(n: usize) -> String {
    let each: Vec<String> = (1..=n)
        .map(|i| format!("(title LIKE ?{i} ESCAPE '\\' OR summary LIKE ?{i} ESCAPE '\\' OR body LIKE ?{i} ESCAPE '\\' OR tags LIKE ?{i} ESCAPE '\\')"))
        .collect();
    format!("SELECT slug, title, summary FROM articles WHERE {} ORDER BY published_at DESC LIMIT {RESULTS_MAX}", each.join(" AND "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_split_on_whitespace_and_limited() {
        assert_eq!(words("  cache   purge "), ["cache", "purge"]);
        assert!(words("").is_empty() && words(" \t\n ").is_empty());
        assert_eq!(words("a b c d e f g").len(), WORDS_MAX);
        // Only the first QUERY_MAX characters count (a word cut there is kept as cut)
        let long = format!("{} tail", "x".repeat(QUERY_MAX));
        assert_eq!(words(&long), ["x".repeat(QUERY_MAX)]);
        // Characters, not bytes: a multi-byte query is not cut inside a character
        assert_eq!(
            words(&"é".repeat(QUERY_MAX + 5))[0].chars().count(),
            QUERY_MAX
        );
    }

    #[test]
    fn wildcards_in_a_word_match_themselves() {
        assert_eq!(like_pattern("cache"), "%cache%");
        assert_eq!(like_pattern("100%"), "%100\\%%");
        assert_eq!(like_pattern("a_b"), "%a\\_b%");
        assert_eq!(like_pattern("c:\\x"), "%c:\\\\x%");
    }

    #[test]
    fn the_sql_has_one_bound_parameter_per_word_and_no_word_in_it() {
        let s = sql(2);
        assert!(s.contains("?1") && s.contains("?2") && !s.contains("?3"));
        assert_eq!(s.matches(" AND ").count(), 1);
        assert!(s.ends_with(&format!("LIMIT {RESULTS_MAX}")));
        assert_eq!(s.matches("ESCAPE '\\'").count(), 8);
    }
}
