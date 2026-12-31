//! Rules for the demo login. Not real authentication (you only enter a name). Hermet owns the session mechanism.

/// Name of the KV binding for sessions.
#[cfg(target_arch = "wasm32")]
pub const KV: hermet::Kv = crate::bindings::SESSIONS;

/// The names of the sample authors (their posts come from the migrations). They are read-only.
pub const SAMPLE_AUTHORS: [&str; 3] = ["alice", "bob", "carol"];

/// The session value that holds the name to show (the user ID is random and not shown)
pub const NAME: &str = "name";

/// Fixed display label for the editor session (the `EDITOR_NAME` secret is never stored or rendered).
/// Parentheses are not accepted by [`valid_name`], so no writer can log in under this label.
pub const EDITOR_LABEL: &str = "(editor)";

/// Session values written when the editor logs in.
pub const EDITOR_SESSION_VALUES: &[(&str, &str)] = &[(NAME, EDITOR_LABEL)];

/// Accepted form of a demo user name (letters, digits, - and _, up to 32 characters).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Checks a login name against the configured `EDITOR_NAME` secret in constant time (fixed-length digests, so
/// differing lengths do not short-circuit).
pub fn matches_editor(configured: &str, input: &str) -> bool {
    if configured.is_empty() {
        return false;
    }
    const KEY: &[u8] = b"hermet-knowledge-base-editor";
    let want = hermet::hmac_sha256(KEY, configured.as_bytes());
    let got = hermet::hmac_sha256(KEY, input.as_bytes());
    hermet::constant_time_eq(&want, &got)
}

/// The name shown in the header for a logged-in session.
///
/// The editor always gets [`EDITOR_LABEL`], ignoring any `NAME` value left in a session created before this fix.
pub fn display_name(session: &hermet::Session) -> &str {
    if session.member == crate::members::EDITOR {
        EDITOR_LABEL
    } else {
        session.value(NAME).unwrap_or(&session.user.id)
    }
}

#[cfg(test)]
mod tests {
    use hermet::{Session, User};

    use super::*;
    use crate::members::{DEMO, EDITOR, WRITER};

    #[test]
    fn editor_label_cannot_be_chosen_by_a_writer() {
        assert!(!valid_name(EDITOR_LABEL));
        assert_eq!(EDITOR_SESSION_VALUES, &[(NAME, EDITOR_LABEL)]);
    }

    #[test]
    fn editor_display_name_never_shows_stored_secret() {
        let legacy = Session {
            user: User {
                id: "editor".into(),
            },
            member: EDITOR,
            values: vec![(NAME.into(), "my-secret-editor-name".into())],
        };
        assert_eq!(display_name(&legacy), EDITOR_LABEL);

        let empty = Session {
            user: User {
                id: "editor".into(),
            },
            member: EDITOR,
            values: vec![],
        };
        assert_eq!(display_name(&empty), EDITOR_LABEL);
    }

    #[test]
    fn non_editor_display_name_uses_stored_name_or_user_id() {
        let writer = Session {
            user: User {
                id: "w-0123".into(),
            },
            member: WRITER,
            values: vec![(NAME.into(), "hanako".into())],
        };
        assert_eq!(display_name(&writer), "hanako");

        let demo = Session {
            user: User { id: "alice".into() },
            member: DEMO,
            values: vec![],
        };
        assert_eq!(display_name(&demo), "alice");
    }

    #[test]
    fn editor_secret_matching() {
        assert!(matches_editor("secret-editor-value", "secret-editor-value"));
        assert!(!matches_editor(
            "secret-editor-value",
            "secret-editor-other"
        ));
        assert!(!matches_editor("secret-editor-value", "short"));
        assert!(!matches_editor("", ""));
        assert!(!matches_editor("", "anything"));
    }
}
