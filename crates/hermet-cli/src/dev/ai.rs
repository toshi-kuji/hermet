//! `dev/ai.json` of the site: what `hermet dev` answers a call to Workers AI with. No model is called.
//!
//! ```json
//! {
//!   "@cf/google/gemma-4-26b-a4b-it": [
//!     { "when": "FAIL", "error": { "code": 3040, "message": "Capacity temporarily exceeded" } },
//!     { "answer": { "choices": [{ "message": { "content": "A summary." } }] } }
//!   ],
//!   "@cf/deepgram/aura-2-en": [{ "file": "hello.mp3" }]
//! }
//! ```
//!
//! The file is checked here, before the version served until now is stopped; `ai.js` finds the entry for a call.

use std::path::Path;

use crate::json::Json;

/// The file, as the output names it.
pub(crate) const FILE: &str = "dev/ai.json";

/// The answers of a site: the file's own JSON text, and the files its entries name, each with its bytes.
#[derive(Debug, Default, PartialEq, Hash)]
pub(crate) struct Answers {
    pub(crate) json: String,
    pub(crate) files: Vec<(String, Vec<u8>)>,
    /// The models that have an answer, for the lines `hermet dev` prints at start
    pub(crate) models: Vec<String>,
}

/// The answers of the site in `dir`. `None` when it has no such file.
pub(crate) fn read(dir: &Path) -> Result<Option<Answers>, String> {
    let folder = dir.join("dev");
    let json = match std::fs::read_to_string(folder.join("ai.json")) {
        Ok(json) => json,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {FILE} ({e})")),
    };
    let (models, names) = check(&json).map_err(|why| format!("{FILE}: {why}"))?;
    let mut files = Vec::new();
    for name in names {
        let bytes = std::fs::read(folder.join(&name)).map_err(|e| {
            format!("{FILE}: cannot read the file {name:?}, looked for in the folder dev ({e})")
        })?;
        files.push((name, bytes));
    }
    Ok(Some(Answers {
        json,
        files,
        models,
    }))
}

/// Whether the text is what `ai.js` reads: the models that have an answer, and the files that are named (each once).
fn check(text: &str) -> Result<(Vec<String>, Vec<String>), String> {
    if let Some(line) = other_space(text) {
        return Err(format!(
            "line {line} has a space that JSON does not have (a full-width or no-break space, say)"
        ));
    }
    let Some(Json::Obj(models)) = Json::parse(text) else {
        return Err("it is not a JSON object with the models' names as its keys".to_string());
    };
    let mut files: Vec<String> = Vec::new();
    for (i, (model, entries)) in models.iter().enumerate() {
        if models[..i].iter().any(|(before, _)| before == model) {
            return Err(format!(
                "the model {model:?} is there twice. Write its entries in one list"
            ));
        }
        if entries.list().is_empty() {
            return Err(format!(
                "the model {model:?} takes a list with one entry or more: [{{ \"answer\": … }}]"
            ));
        }
        let mut fits_all = false;
        let mut whens: Vec<&str> = Vec::new();
        for (n, entry) in entries.list().iter().enumerate() {
            let at = format!("entry {} of the model {model:?}", n + 1);
            if fits_all {
                return Err(format!("{at} is never reached: the entry before it has no \"when\", so it fits every call"));
            }
            if let Some(file) = check_entry(entry).map_err(|why| format!("{at} {why}"))? {
                if !files.contains(&file) {
                    files.push(file);
                }
            }
            let when = entry.get("when").and_then(Json::str);
            if let Some(when) = when {
                if let Some(before) = whens.iter().position(|before| when.contains(before)) {
                    return Err(format!("{at} is never reached: every text that has its \"when\" has the \"when\" of entry {} too. Write the more specific one first, or remove one", before + 1));
                }
                whens.push(when);
            }
            fits_all = when.is_none();
        }
    }
    Ok((models.into_iter().map(|(model, _)| model).collect(), files))
}

/// One entry: its keys, and the file it names, if it does.
fn check_entry(entry: &Json) -> Result<Option<String>, String> {
    let Json::Obj(fields) = entry else {
        return Err("is not an object".to_string());
    };
    for (i, (key, _)) in fields.iter().enumerate() {
        if !["when", "answer", "file", "error"].contains(&key.as_str()) {
            return Err(format!("has the key {key:?}. The keys are \"when\", and one of \"answer\", \"file\" and \"error\""));
        }
        if fields[..i].iter().any(|(before, _)| before == key) {
            return Err(format!("has the key {key:?} twice"));
        }
    }
    if fields.iter().filter(|(key, _)| key != "when").count() != 1 {
        return Err("needs exactly one of \"answer\", \"file\" and \"error\"".to_string());
    }
    if entry
        .get("when")
        .is_some_and(|when| when.str().is_none_or(str::is_empty))
    {
        return Err(
            "has a \"when\" that is not a text to look for in the call's input".to_string(),
        );
    }
    if let Some(error) = entry.get("error") {
        let shape = matches!(error, Json::Obj(fields) if fields.len() == 2)
            && matches!(error.get("code"), Some(Json::Int(1..)))
            && error.get("message").and_then(Json::str).is_some();
        if !shape {
            return Err(
                "has an \"error\" that is not { \"code\": 3040, \"message\": \"…\" }".to_string(),
            );
        }
    }
    let Some(file) = entry.get("file") else {
        return Ok(None);
    };
    // Inside the folder dev, written with / on every system
    match file.str() {
        Some(name) if !name.contains(['\\', ':']) && name.split('/').all(|part| !matches!(part, "" | "." | "..")) => Ok(Some(name.to_string())),
        _ => Err("has a \"file\" that is not a path inside the folder dev (\"cat.png\", \"audio/hello.mp3\")".to_string()),
    }
}

/// The first line with whitespace between the values that JSON does not take. The reader here passes over it, and
/// workerd, which reads the same text, would not start.
fn other_space(text: &str) -> Option<usize> {
    let (mut line, mut quoted, mut escaped) = (1, false, false);
    for c in text.chars() {
        match c {
            '\n' => line += 1,
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ if !quoted && c.is_whitespace() && !matches!(c, ' ' | '\t' | '\r') => {
                return Some(line)
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_file_holds() {
        let text = r#"{ "@cf/a": [{ "when": "FAIL", "error": { "code": 3040, "message": "busy" } }, { "answer": { "response": "　full-width inside a text" } }],
            "@cf/b": [{ "when": "cat", "file": "img/cat.png" }, { "file": "dog.png" }], "@cf/c": [{ "answer": null }, { "file": "dog.png" }] }"#;
        assert!(check(text)
            .unwrap_err()
            .contains("entry 2 of the model \"@cf/c\" is never reached"));
        let text = text.replace("{ \"answer\": null }, ", "");
        assert_eq!(
            check(&text),
            Ok((
                vec![
                    "@cf/a".to_string(),
                    "@cf/b".to_string(),
                    "@cf/c".to_string()
                ],
                vec!["img/cat.png".to_string(), "dog.png".to_string()]
            ))
        );
        assert_eq!(check("{}"), Ok((vec![], vec![])));
        // The longer text first: both can be reached
        assert!(
            check(r#"{"m":[{"when":"busy today","answer":1},{"when":"busy","answer":2}]}"#).is_ok()
        );
    }

    #[test]
    fn what_is_refused_says_where() {
        for (text, why) in [
            ("[]", "not a JSON object"),
            ("{", "not a JSON object"),
            ("{\n\u{3000}}", "line 2 has a space that JSON does not have"),
            (r#"{"m":[{"answer":1}],"m":[{"answer":2}]}"#, "the model \"m\" is there twice"),
            (r#"{"m":[]}"#, "takes a list with one entry or more"),
            (r#"{"m":{"answer":1}}"#, "takes a list with one entry or more"),
            (r#"{"m":[1]}"#, "entry 1 of the model \"m\" is not an object"),
            (r#"{"m":[{"when":"x"}]}"#, "needs exactly one of"),
            (r#"{"m":[{"answer":1,"file":"a"}]}"#, "needs exactly one of"),
            (r#"{"m":[{"answer":1,"answer":2}]}"#, "has the key \"answer\" twice"),
            (r#"{"m":[{"anwser":1}]}"#, "has the key \"anwser\""),
            (r#"{"m":[{"when":"","answer":1}]}"#, "has a \"when\" that is not a text"),
            (r#"{"m":[{"when":"cold","answer":0},{"when":"busy","answer":1},{"when":"so busy today","answer":2}]}"#, "entry 3 of the model \"m\" is never reached: every text that has its \"when\" has the \"when\" of entry 2 too"),
            (r#"{"m":[{"when":"busy","answer":1},{"when":"busy","answer":2}]}"#, "entry 2 of the model \"m\" is never reached"),
            (r#"{"m":[{"error":"busy"}]}"#, "has an \"error\" that is not"),
            (r#"{"m":[{"error":{"code":"3040","message":"x"}}]}"#, "has an \"error\" that is not"),
            (r#"{"m":[{"file":"../secret"}]}"#, "has a \"file\" that is not a path inside the folder dev"),
            (r#"{"m":[{"file":"/etc/passwd"}]}"#, "has a \"file\" that is not a path inside the folder dev"),
            (r#"{"m":[{"file":"C:/x"}]}"#, "has a \"file\" that is not a path inside the folder dev"),
        ] {
            let said = check(text).unwrap_err();
            assert!(said.contains(why), "{text}: {said}");
        }
    }
}
