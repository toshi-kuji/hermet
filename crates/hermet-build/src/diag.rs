//! Check results (diagnostics). The build (build.rs) and the CLI (`hermet check`) use the same ones (Hermet CLI design doc, "check design").
//!
//! The build turns diagnostics into text and stops. The CLI prints them as they are (human-readable text, or `--format json`).
//! `code` is a stable name that lets AI agents identify a problem without relying on the wording. The text (`message`) may change.

/// Severity of a diagnostic. `Warning` does not stop the build (e.g. a notice that the Worker name or storage is the same as another environment's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// One problem found by a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Stable name of the kind of problem (`wrangler.gate_cache_enabled` etc.)
    pub code: &'static str,
    /// Path relative to the site root (`wrangler.toml`, `src/pages/List.html`)
    pub file: String,
    /// Line (only when known; 1-based)
    pub line: Option<usize>,
    /// Name of the environment, if the problem is inside `[env.X]` of wrangler.toml. For a site configured in Rust: the
    /// name of the mode the problem is in (none for `default`, as the top level of wrangler.toml has none)
    pub env: Option<String>,
    /// Config key (`exports.default.cache.enabled`, `d1_databases[CATALOG].database_id`)
    pub key: Option<String>,
    /// What is wrong (usually including how to fix it)
    pub message: String,
    /// How to fix it (only when it can be stated separately from the message)
    pub fix: Option<String>,
}

impl Diagnostic {
    pub fn new(code: &'static str, file: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            file: file.into(),
            line: None,
            env: None,
            key: None,
            message: message.into(),
            fix: None,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn line(mut self, line: usize) -> Self {
        self.line = Some(line);
        self
    }

    pub fn env(mut self, env: impl Into<String>) -> Self {
        self.env = Some(env.into());
        self
    }

    pub fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    pub fn warning(mut self) -> Self {
        self.severity = Severity::Warning;
        self
    }

    /// Text of a config problem. A problem in `[env.X]` of wrangler.toml gets a `[env.X] ` prefix (the existing format);
    /// a problem in mode X of a site configured in Rust (the file is `cloudflare.rs`) gets `mode X: `.
    pub fn config_text(&self) -> String {
        match &self.env {
            Some(mode) if self.file == crate::CONFIG_RS => format!("mode {mode}: {}", self.message),
            Some(env) => format!("[env.{env}] {}", self.message),
            None => self.message.clone(),
        }
    }

    /// One line for humans: `file:line: [env.X] message`.
    pub fn text(&self) -> String {
        let at = match self.line {
            Some(line) => format!("{}:{line}", self.file),
            None => self.file.clone(),
        };
        format!(
            "{}: {}",
            hermet_syntax::display_text(&at),
            hermet_syntax::display_text(&self.config_text())
        )
    }

    /// One JSON object. The key order is fixed. Missing values are `null`.
    pub fn to_json(&self) -> String {
        let opt = |v: &Option<String>| {
            v.as_deref()
                .map(json_string)
                .unwrap_or_else(|| "null".to_string())
        };
        format!(
            "{{\"severity\":{},\"code\":{},\"file\":{},\"line\":{},\"env\":{},\"key\":{},\"message\":{},\"fix\":{}}}",
            json_string(if self.severity == Severity::Error { "error" } else { "warning" }),
            json_string(self.code),
            json_string(&self.file),
            self.line.map(|l| l.to_string()).unwrap_or_else(|| "null".to_string()),
            opt(&self.env),
            opt(&self.key),
            json_string(&self.message),
            opt(&self.fix),
        )
    }
}

/// Encodes a string as a JSON string (a small implementation to avoid adding serde; control characters become `\u00XX`).
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_escapes_control_characters_and_json_preserves_the_fields() {
        let d = Diagnostic::new("x.y", "src/one\ntwo.rs", "name\u{1b}\u{9b}").line(3);
        assert_eq!(d.text(), r"src/one\ntwo.rs:3: name\u001b\u009b");
        let json = crate::json::Json::parse(&d.to_json()).unwrap();
        assert_eq!(json.get("file").unwrap().str(), Some(d.file.as_str()));
        assert_eq!(json.get("message").unwrap().str(), Some(d.message.as_str()));
    }

    #[test]
    fn json_escapes() {
        assert_eq!(
            json_string("a\"b\\c\nd\u{1}é"),
            "\"a\\\"b\\\\c\\nd\\u0001é\""
        );
        let d = Diagnostic::new("x.y", "wrangler.toml", "bad")
            .env("staging")
            .key("cache.enabled")
            .line(3);
        assert_eq!(d.to_json(), "{\"severity\":\"error\",\"code\":\"x.y\",\"file\":\"wrangler.toml\",\"line\":3,\"env\":\"staging\",\"key\":\"cache.enabled\",\"message\":\"bad\",\"fix\":null}");
        assert_eq!(d.text(), "wrangler.toml:3: [env.staging] bad");
        assert_eq!(d.config_text(), "[env.staging] bad");
    }
}
