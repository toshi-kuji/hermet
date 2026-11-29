//! A small JSON reader for Cloudflare API responses (so we don't add serde).
//! It reads little more than `success`, `errors[].code`, `errors[].message`, and the strings inside `result`.

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub(crate) fn parse(text: &str) -> Option<Json> {
        let chars: Vec<char> = text.chars().collect();
        let mut at = 0;
        let value = value(&chars, &mut at, 0)?;
        skip(&chars, &mut at);
        (at == chars.len()).then_some(value)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn list(&self) -> &[Json] {
        match self {
            Json::Arr(a) => a,
            _ => &[],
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
            while c.get(*at).is_some_and(|ch| ch.is_ascii_alphanumeric() || "+-.".contains(*ch)) {
                *at += 1;
            }
            let word: String = c[start..*at].iter().collect();
            match word.as_str() {
                "true" => Some(Json::Bool(true)),
                "false" => Some(Json::Bool(false)),
                "null" => Some(Json::Null),
                n => n.parse().ok().map(Json::Num),
            }
        }
    }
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
                            u32::from_str_radix(&hex, 16).ok()
                        };
                        let mut code = unit(at)?;
                        // surrogate pair
                        if (0xd800..0xdc00).contains(&code) && c.get(*at) == Some(&'\\') && c.get(*at + 1) == Some(&'u') {
                            *at += 2;
                            let low = unit(at)?;
                            code = 0x10000 + ((code - 0xd800) << 10) + (low.wrapping_sub(0xdc00) & 0x3ff);
                        }
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_api_responses() {
        let j = Json::parse(r#"{"success":false,"errors":[{"code":10007,"message":"This Worker does not exist \"x\" \u3042\ud83d\ude00"}],"result":null}"#).unwrap();
        assert_eq!(j.get("success"), Some(&Json::Bool(false)));
        let e = &j.get("errors").unwrap().list()[0];
        assert_eq!(e.get("code"), Some(&Json::Num(10007.0)));
        assert_eq!(e.get("message").unwrap().str(), Some("This Worker does not exist \"x\" あ😀"));
        assert_eq!(j.get("result"), Some(&Json::Null));
        assert_eq!(Json::parse(r#" {"result":{"subdomain":"me"},"a":[1,-2.5e1,true,[]],"o":{}} "#).unwrap().get("result").unwrap().get("subdomain").unwrap().str(), Some("me"));
        for bad in ["", "{", "{\"a\":}", "[1,]", "{\"a\":1} x", "<html>"] {
            assert_eq!(Json::parse(bad), None, "{bad}");
        }
    }
}
