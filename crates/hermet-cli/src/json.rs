//! The JSON reader the CLI reads Cloudflare API responses and its own files with: the one of `hermet-build`
//! (`hermet_build::json`), which also reads the resolved configuration. One reader, so what is JSON does not depend on
//! which part of Hermet reads it.
//!
//! Until 2026-11-30 this file held an older copy that took more than JSON: any word `f64::from_str` takes was a number
//! (`inf`, `nan`, `+1`, `.5`), an unknown escape was read as its letter, raw control characters passed, and a high
//! surrogate followed by an escape that is not a low surrogate became an unrelated character. A response cut off into
//! something like `[inf]` was then read as an answer.

pub(crate) use hermet_build::json::Json;

#[cfg(test)]
mod tests {
    use super::*;

    /// What the older copy took and JSON does not have: refused, so the caller reports an answer it cannot read.
    #[test]
    fn only_json_is_read() {
        for not_json in [
            "{\"success\":nan}",
            "[inf]",
            "[+1]",
            "[.5]",
            "[\"\\q\"]",
            "[\"a\tb\"]",
            "[\"\\ud83d\\u0041\"]",
        ] {
            assert_eq!(Json::parse(not_json), None, "{not_json}");
        }
        let reply = Json::parse("{\"success\":true,\"errors\":[{\"code\":10000,\"message\":\"x\"}],\"result_info\":{\"page\":1,\"per_page\":2.0}}").unwrap();
        assert_eq!(reply.get("success"), Some(&Json::Bool(true)));
        assert_eq!(
            reply.get("errors").unwrap().list()[0]
                .get("code")
                .and_then(Json::number),
            Some(10000.0)
        );
        assert_eq!(
            reply
                .get("result_info")
                .unwrap()
                .get("per_page")
                .and_then(Json::number),
            Some(2.0)
        );
    }
}
