//! A small JSON reader (so the build does not add serde). Reads the resolved configuration the config runner prints
//! (`hermet_config::Resolved::to_json`). The same reader as the CLI's, which reads Cloudflare API responses with it.

use crate::diag::json_string;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// A number written without fraction or exponent, kept exactly (an `i64`; a float would round above 2^53)
    Int(i64),
    /// Any other number
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Option<Json> {
        let chars: Vec<char> = text.chars().collect();
        let mut at = 0;
        let value = value(&chars, &mut at, 0)?;
        skip(&chars, &mut at);
        (at == chars.len()).then_some(value)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    /// A number, whichever way it was written (`3` is `Json::Int`, `3.5` and `3e2` are `Json::Num`). For a reader that
    /// only compares or counts; one that needs every digit of an integer matches `Json::Int`.
    pub fn number(&self) -> Option<f64> {
        match self {
            Json::Int(n) => Some(*n as f64),
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Json] {
        match self {
            Json::Arr(a) => a,
            _ => &[],
        }
    }
}

/// Writes the value as JSON text, without spaces. What was read comes back: the same fields in the same order, and a
/// number with a fraction or an exponent as a float (`1.0` is not written as `1`).
impl std::fmt::Display for Json {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Int(n) => write!(f, "{n}"),
            Json::Num(n) => write!(f, "{n:?}"),
            Json::Str(s) => f.write_str(&json_string(s)),
            Json::Arr(items) => {
                f.write_str("[")?;
                for (i, item) in items.iter().enumerate() {
                    write!(f, "{}{item}", if i == 0 { "" } else { "," })?;
                }
                f.write_str("]")
            }
            Json::Obj(fields) => {
                f.write_str("{")?;
                for (i, (key, value)) in fields.iter().enumerate() {
                    let comma = if i == 0 { "" } else { "," };
                    write!(f, "{comma}{}:{value}", json_string(key))?;
                }
                f.write_str("}")
            }
        }
    }
}

fn skip(c: &[char], at: &mut usize) {
    while c.get(*at).is_some_and(|ch| ch.is_whitespace()) {
        *at += 1;
    }
}

fn value(c: &[char], at: &mut usize, depth: usize) -> Option<Json> {
    if depth > 64 {
        return None;
    }
    skip(c, at);
    match c.get(*at)? {
        '{' => {
            *at += 1;
            let mut fields = Vec::new();
            skip(c, at);
            if c.get(*at) == Some(&'}') {
                *at += 1;
                return Some(Json::Obj(fields));
            }
            loop {
                skip(c, at);
                let key = string(c, at)?;
                skip(c, at);
                if c.get(*at) != Some(&':') {
                    return None;
                }
                *at += 1;
                fields.push((key, value(c, at, depth + 1)?));
                skip(c, at);
                match c.get(*at)? {
                    ',' => *at += 1,
                    '}' => {
                        *at += 1;
                        return Some(Json::Obj(fields));
                    }
                    _ => return None,
                }
            }
        }
        '[' => {
            *at += 1;
            let mut items = Vec::new();
            skip(c, at);
            if c.get(*at) == Some(&']') {
                *at += 1;
                return Some(Json::Arr(items));
            }
            loop {
                items.push(value(c, at, depth + 1)?);
                skip(c, at);
                match c.get(*at)? {
                    ',' => *at += 1,
                    ']' => {
                        *at += 1;
                        return Some(Json::Arr(items));
                    }
                    _ => return None,
                }
            }
        }
        '"' => string(c, at).map(Json::Str),
        _ => {
            let start = *at;
            while c
                .get(*at)
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || "+-.".contains(*ch))
            {
                *at += 1;
            }
            let word: String = c[start..*at].iter().collect();
            match word.as_str() {
                "true" => Some(Json::Bool(true)),
                "false" => Some(Json::Bool(false)),
                "null" => Some(Json::Null),
                n => number(n),
            }
        }
    }
}

/// A JSON number: `-?digits`, then an optional fraction and exponent. Words that Rust's float parser would also take
/// (`NaN`, `inf`, `infinity`, a leading `+` or `.`) are not JSON and are refused. Without fraction and exponent it is an
/// integer and is read as `i64` directly (refused if it does not fit: it is never rounded).
fn number(word: &str) -> Option<Json> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = word.strip_prefix('-').unwrap_or(word);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (unsigned, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (mantissa, None),
    };
    // No leading zeros (`01`, `-00`): JSON allows a lone 0 only
    if whole.len() > 1 && whole.starts_with('0') {
        return None;
    }
    if !digits(whole)
        || fraction.is_some_and(|f| !digits(f))
        || exponent.is_some_and(|e| !digits(e.strip_prefix(['+', '-']).unwrap_or(e)))
    {
        return None;
    }
    if fraction.is_none() && exponent.is_none() {
        return word.parse().ok().map(Json::Int);
    }
    word.parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
        .map(Json::Num)
}

fn string(c: &[char], at: &mut usize) -> Option<String> {
    if c.get(*at) != Some(&'"') {
        return None;
    }
    *at += 1;
    let mut out = String::new();
    loop {
        let ch = *c.get(*at)?;
        *at += 1;
        match ch {
            '"' => return Some(out),
            '\\' => {
                let e = *c.get(*at)?;
                *at += 1;
                match e {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let unit = |at: &mut usize| -> Option<u32> {
                            let hex: String = c.get(*at..*at + 4)?.iter().collect();
                            *at += 4;
                            // Four hex digits exactly (from_str_radix alone would also take a sign)
                            hex.chars()
                                .all(|h| h.is_ascii_hexdigit())
                                .then(|| u32::from_str_radix(&hex, 16).ok())
                                .flatten()
                        };
                        let code = unit(at)?;
                        let scalar = match code {
                            // A high surrogate must be followed by an escaped low surrogate; together they are one character
                            0xd800..=0xdbff => {
                                if c.get(*at) != Some(&'\\') || c.get(*at + 1) != Some(&'u') {
                                    return None;
                                }
                                *at += 2;
                                let low = unit(at)?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return None;
                                }
                                0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00)
                            }
                            // A low surrogate on its own is not a character
                            0xdc00..=0xdfff => return None,
                            other => other,
                        };
                        out.push(char::from_u32(scalar)?);
                    }
                    // JSON's own escapes only: anything else (\q, \x41) is refused, not read as the letter
                    '"' | '\\' | '/' => out.push(e),
                    _ => return None,
                }
            }
            // A control character must be written as an escape; raw, it is not JSON
            other if (other as u32) < 0x20 => return None,
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_objects_arrays_strings_and_numbers() {
        let j = Json::parse(
            r#" {"a":{"b":"x \"y\" \u3042"},"list":[1,-2.5e1,true,[]],"o":{},"n":null} "#,
        )
        .unwrap();
        assert_eq!(
            j.get("a").unwrap().get("b").unwrap().str(),
            Some("x \"y\" あ")
        );
        assert_eq!(
            j.get("list").unwrap().list(),
            [
                Json::Int(1),
                Json::Num(-25.0),
                Json::Bool(true),
                Json::Arr(vec![])
            ]
        );
        assert_eq!(j.get("n"), Some(&Json::Null));
        for bad in ["", "{", "{\"a\":}", "[1,]", "{\"a\":1} x", "<html>"] {
            assert_eq!(Json::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn what_is_written_reads_back_as_the_same_value() {
        let text =
            r#"{"b":[1,-2.5,1.0,true,null,[],{}],"a":{"x \"y\"":"あ\n\\"},"n":9007199254740993}"#;
        let value = Json::parse(text).unwrap();
        assert_eq!(value.to_string(), text);
        for number in ["0.1", "1e300", "1e-7", "-0.0"] {
            let value = Json::parse(number).unwrap();
            assert_eq!(Json::parse(&value.to_string()), Some(value), "{number}");
        }
    }

    #[test]
    fn escapes_are_json_escapes_or_nothing() {
        let read = |text: &str| Json::parse(text).and_then(|j| j.str().map(str::to_string));
        assert_eq!(
            read(r#""\" \\ \/ \b \f \n \r \t""#).as_deref(),
            Some("\" \\ / \u{8} \u{c} \n \r \t")
        );
        assert_eq!(read(r#""\u3042\u0041""#).as_deref(), Some("あA"));
        // A surrogate pair is one character
        assert_eq!(read(r#""\uD83D\uDE00""#).as_deref(), Some("😀"));
        assert_eq!(read(r#""\ud83d\ude00!""#).as_deref(), Some("😀!"));
        for bad in [
            r#""\q""#, // not an escape (was read as q)
            r#""\x41""#,
            r#""\uD800\u0041""#, // a high surrogate followed by something that is not a low surrogate (was read as one made-up character)
            r#""\uD800""#,       // a high surrogate alone
            r#""\uD800x""#,
            r#""\uDE00""#,       // a low surrogate alone
            r#""\uDE00\uD83D""#, // the two the wrong way round
            r#""\u12""#,         // too few digits
            r#""\u+123""#,       // a sign is not a hex digit
            r#""\u12G4""#,
        ] {
            assert_eq!(Json::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn integers_are_exact_and_only_json_numbers_are_numbers() {
        // Above 2^53 a float cannot hold every integer; these must come back as written
        for n in [
            9007199254740993_i64,
            -9007199254740993,
            i64::MAX,
            i64::MIN,
            0,
            -1,
        ] {
            assert_eq!(Json::parse(&n.to_string()), Some(Json::Int(n)), "{n}");
        }
        assert_eq!(Json::parse("1.5"), Some(Json::Num(1.5)));
        assert_eq!(Json::parse("0.5"), Some(Json::Num(0.5)));
        assert_eq!(Json::parse("-0"), Some(Json::Int(0)));
        assert_eq!(Json::parse(r#""a\nb\t""#), Some(Json::Str("a\nb\t".into())));
        assert_eq!(Json::parse("-2.5e1"), Some(Json::Num(-25.0)));
        assert_eq!(Json::parse("1E2"), Some(Json::Num(100.0)));
        // Not JSON, though Rust's float parser would read them; and an integer that does not fit is refused, not rounded
        for bad in [
            "NaN",
            "nan",
            "inf",
            "-inf",
            "infinity",
            "+1",
            ".5",
            "1.",
            "1e",
            "--1",
            "1e400",
            "9223372036854775808",
            "01",
            "-00",
            "00",
            "01.5",
            "\"a\nb\"",
            "\"a\tb\"",
            "\"\u{0}\"",
        ] {
            assert_eq!(Json::parse(bad), None, "{bad}");
        }
    }
}
