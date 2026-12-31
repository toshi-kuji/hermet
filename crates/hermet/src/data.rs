//! The boundary between shared data and per-user data (plan chapter 13, D27). It also runs outside Workers, so it is tested natively.

/// Whether `Shared` accepts this SQL. Read-only: a single statement that starts with `SELECT`.
///
/// Some statements go from `WITH` into a write, such as `WITH … DELETE`, so `WITH` is refused too.
/// A statement-terminating `;` is allowed once, at the end (`SELECT …;`). A `;` inside a string is passed as a `?` argument.
/// Leading whitespace and comments (`-- …` lines, `/* … */`) are skipped before checking (2026-11-18: SELECTs with explanatory comments were being refused).
/// An unclosed `/*` is refused. `EXPLAIN` and `PRAGMA` are refused too (only statements that start with `SELECT`).
pub fn read_only_sql(sql: &str) -> bool {
    let Some(s) = skip_leading_comments(sql) else {
        return false;
    };
    let s = s.trim();
    let s = s.strip_suffix(';').unwrap_or(s).trim_end();
    let head: String = s.chars().take(7).collect::<String>().to_ascii_uppercase();
    head.starts_with("SELECT")
        && head
            .chars()
            .nth(6)
            .is_none_or(|c| c.is_whitespace() || c == '*')
        && !s.contains(';')
}

/// The rest after skipping leading whitespace and comments. `None` for an unclosed `/*`.
fn skip_leading_comments(sql: &str) -> Option<&str> {
    let mut s = sql;
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = &rest[rest.find("*/")? + 2..];
        } else {
            return Some(s);
        }
    }
}

/// Whether a file that is the same for everyone (a `File` of `Api::get(shared(…), …)`) may be read from R2: only from a bucket declared with
/// `App::shared_r2(binding, prefix)`, and only when the key starts with that prefix (added 2026-11-20 after review. Before, any key in any bucket
/// could be read, so if a handler wrote a members-only key, it ended up in the public cache). An R2 key is just a string, and `..` and the like
/// mean nothing, so only the prefix match is checked. An empty prefix means the whole bucket.
pub fn shared_r2_allows(areas: &[(&str, &str)], bucket: &str, key: &str) -> bool {
    areas
        .iter()
        .any(|(b, prefix)| *b == bucket && key.starts_with(prefix))
}

/// Whether this is the name of a shared-data binding (declared with `App::shared_d1` or `App::shared_kv`; pass that kind's list).
pub fn is_shared(name: &str, shared: &[&str]) -> bool {
    shared.contains(&name)
}

/// If the binding name cannot be used from site code (`Bindings`), returns the reason (plan chapter 13, D27, D33).
///
/// - The session KV: so that the site cannot forge sessions
/// - Hermet session signing keys (`HERMET_SESSION_KEY_*`): only Hermet reads them, to sign and verify session cookies,
///   so site code cannot forge session cookies
/// - Webhook signing secrets (the secret names given to `Verify`): only Hermet reads them, to verify signatures. Ordinary handlers,
///   middleware, and the webhook handler itself cannot read them, so a leak cannot be used to forge notifications (2026-11-21)
///
/// - The secret of a login flow (`EmailLogin::secret`): only Hermet reads it, for what is stored of the codes. With
///   it and the database, every code that is open could be worked out; a handler or a Server Island that cannot read
///   it cannot give it away
///
/// A D1 or KV the Shared Renderer reads (`App::shared_d1`, `App::shared_kv`) is not refused (2026-11-28): forms, APIs, Server
/// Islands, webhooks and middleware read and write it like any other. Until then it was, so that "code that carries user
/// input cannot write data served to everyone"; that made every site keep two databases and publish through a scheduled
/// job, to prevent what is the site's to decide. What keeps one visitor's data out of the shared HTML is that a page's
/// load receives no session and can only SELECT.
pub fn binding_refusal(
    name: &str,
    sessions_kv: Option<&str>,
    webhook_secrets: &[&str],
    login_secrets: &[&str],
) -> Option<String> {
    if sessions_kv == Some(name) {
        return Some(format!(
            "{name} is the session store and cannot be used here (use Deps::sessions)"
        ));
    }
    if name.starts_with(hermet_syntax::SESSION_KEY_PREFIX) {
        return Some(format!("{name} is a Hermet session signing key and cannot be read here (Hermet owns session keys)"));
    }
    if webhook_secrets.contains(&name) {
        return Some(format!("{name} is a webhook signing secret or the token of a program API and cannot be read here (Hermet checks who sends)"));
    }
    if login_secrets.contains(&name) {
        return Some(format!("{name} is the secret of the login flow and cannot be read here (Hermet reads it for the codes)"));
    }
    None
}

/// If the session KV is also declared as a shared-data KV (`App::shared_kv`), returns why that is refused (2026-11-27).
/// `Shared` would then read session records from the Shared Renderer (served to everyone, cached), and `context::Cron::shared_kv` could write
/// them (forged sessions). `App::sessions` and `App::shared_kv` both call this, so the declaration stops in either order.
/// Another name for the same namespace ID is stopped by the build check `config.binding_same_target`.
pub fn shared_kv_conflict(sessions_kv: Option<&str>, shared_kv: &[&str]) -> Option<String> {
    let kv = sessions_kv?;
    is_shared(kv, shared_kv)
        .then(|| format!("{kv} is the session store (App::sessions) and cannot also be a shared-data KV (App::shared_kv): use a separate KV namespace"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn binding_refusals() {
        use super::binding_refusal as refuse;
        let secrets = ["STRIPE_WEBHOOK_SECRET", "STRIPE_WEBHOOK_SECRET_OLD"];
        // The databases and KVs the Shared Renderer reads are the site's to use (2026-11-28: no longer refused)
        assert_eq!(refuse("CATALOG", Some("SESSIONS"), &secrets, &[]), None);
        assert_eq!(refuse("NOTICES", Some("SESSIONS"), &secrets, &[]), None);
        assert!(refuse("SESSIONS", Some("SESSIONS"), &secrets, &[])
            .unwrap()
            .contains("session store"));
        // Neither the first secret nor one added with .or can be read
        for name in secrets {
            assert!(
                refuse(name, Some("SESSIONS"), &secrets, &[])
                    .unwrap()
                    .contains("webhook signing secret"),
                "{name}"
            );
        }
        // Other secrets (admin name, external API keys, etc.) can be read. Names are case-sensitive (same as Workers bindings)
        assert_eq!(refuse("ADMIN_NAME", Some("SESSIONS"), &secrets, &[]), None);
        assert_eq!(
            refuse("stripe_webhook_secret", Some("SESSIONS"), &secrets, &[]),
            None
        );
        assert_eq!(refuse("sessions", Some("SESSIONS"), &secrets, &[]), None);
        assert_eq!(refuse("STRIPE_WEBHOOK_SECRET", None, &[], &[]), None);
        // The secret of a login flow cannot be read; the same name without the flow can
        assert!(
            refuse("LOGIN_KEY", Some("SESSIONS"), &secrets, &["LOGIN_KEY"])
                .unwrap()
                .contains("login flow")
        );
        assert_eq!(refuse("LOGIN_KEY", Some("SESSIONS"), &secrets, &[]), None);
        assert_eq!(
            refuse("ADMIN_NAME", Some("SESSIONS"), &secrets, &["LOGIN_KEY"]),
            None
        );
        // Hermet session signing keys (HERMET_SESSION_KEY_*) are always refused, whether or not other bindings are declared
        for name in [
            "HERMET_SESSION_KEY_1",
            "HERMET_SESSION_KEY_2",
            "HERMET_SESSION_KEY_",
            "HERMET_SESSION_KEY_CUSTOM",
        ] {
            let msg = refuse(name, Some("SESSIONS"), &secrets, &["LOGIN_KEY"]).unwrap();
            assert!(msg.contains("session signing key"), "{name}: {msg}");
            let msg_empty = refuse(name, None, &[], &[]).unwrap();
            assert!(
                msg_empty.contains("session signing key"),
                "{name}: {msg_empty}"
            );
        }
        // Lowercase and non-matching names remain unaffected (case-sensitive prefix match)
        assert_eq!(
            refuse(
                "hermet_session_key_1",
                Some("SESSIONS"),
                &secrets,
                &["LOGIN_KEY"]
            ),
            None
        );
        assert_eq!(
            refuse(
                "HERMET_SESSION_KEY",
                Some("SESSIONS"),
                &secrets,
                &["LOGIN_KEY"]
            ),
            None
        );
        assert_eq!(
            refuse(
                "MY_HERMET_SESSION_KEY_1",
                Some("SESSIONS"),
                &secrets,
                &["LOGIN_KEY"]
            ),
            None
        );
    }

    #[test]
    fn session_kv_cannot_be_shared() {
        use super::shared_kv_conflict as conflict;
        let why = conflict(Some("SESSIONS"), &["NOTICES", "SESSIONS"]).unwrap();
        assert!(
            why.contains("SESSIONS")
                && why.contains("App::sessions")
                && why.contains("App::shared_kv"),
            "{why}"
        );
        assert_eq!(conflict(Some("SESSIONS"), &["NOTICES"]), None);
        assert_eq!(conflict(Some("SESSIONS"), &[]), None);
        assert_eq!(
            conflict(None, &["SESSIONS"]),
            None,
            "no sessions declared (yet): App::sessions checks again when it is"
        );
        assert_eq!(
            conflict(Some("SESSIONS"), &["sessions"]),
            None,
            "case-sensitive, as binding names are"
        );
    }

    #[test]
    fn shared_r2_area() {
        use super::shared_r2_allows;
        let areas = [("AUDIO", "shared/"), ("PUBLIC", "")];
        assert!(shared_r2_allows(&areas, "AUDIO", "shared/kenpo/1.mp3"));
        assert!(
            !shared_r2_allows(&areas, "AUDIO", "kenpo/1.mp3"),
            "outside the prefix (members-only audio) cannot be read"
        );
        assert!(!shared_r2_allows(&areas, "AUDIO", "sharedx/1.mp3"));
        assert!(
            !shared_r2_allows(&areas, "AUDIO", "Shared/kenpo/1.mp3"),
            "case-sensitive"
        );
        assert!(
            !shared_r2_allows(&areas, "OTHER", "shared/kenpo/1.mp3"),
            "undeclared bucket"
        );
        assert!(shared_r2_allows(&areas, "PUBLIC", "anything"));
        assert!(!shared_r2_allows(&[], "AUDIO", "shared/kenpo/1.mp3"));
    }

    use super::*;

    #[test]
    fn only_single_select() {
        for ok in [
            "SELECT * FROM products",
            "select id, name from products where id = ?",
            "  SELECT 1;",
            "SELECT\n  id\nFROM t",
            "SELECT*FROM t",
        ] {
            assert!(read_only_sql(ok), "{ok}");
        }
        for bad in [
            "DELETE FROM products",
            "UPDATE products SET price = 0",
            "INSERT INTO products VALUES (1)",
            "WITH x AS (SELECT 1) DELETE FROM products",
            "SELECT 1; DELETE FROM products",
            "SELECT 1;;",
            "SELECTED",
            "PRAGMA table_info(products)",
            "",
            "  ",
        ] {
            assert!(!read_only_sql(bad), "{bad}");
        }
        assert!(is_shared("CATALOG", &["CATALOG"]) && !is_shared("USERS", &["CATALOG"]));
    }

    #[test]
    fn leading_comments_are_skipped() {
        // Leading whitespace and comments (-- and /* */) are skipped before checking (2026-11-18, fixed after a review comment)
        for ok in [
            "-- product list\nSELECT * FROM products",
            "/* list */ SELECT 1",
            "  -- a\n  /* b */\n SELECT id FROM t",
            "/**/SELECT 1",
        ] {
            assert!(read_only_sql(ok), "{ok:?}");
        }
        for bad in [
            "-- SELECT\nDELETE FROM products",
            "/* SELECT */ DELETE FROM products",
            "-- SELECT 1",
            "/* SELECT 1",
            "-- x\nWITH x AS (SELECT 1) DELETE FROM products",
            "-- x\nEXPLAIN SELECT 1",
        ] {
            assert!(!read_only_sql(bad), "{bad:?}");
        }
    }
}
