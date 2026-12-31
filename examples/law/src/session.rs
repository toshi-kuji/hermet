//! Rules for the example login. Not real authentication (you only enter a name). Hermet owns the session mechanism.

/// Name of the KV binding for sessions.
pub const KV: hermet::Kv = crate::bindings::SESSIONS;

/// Accepted form of an example user name (letters, digits, - and _, up to 32 characters).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
