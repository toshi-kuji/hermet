//! Rules for the demo login. Not real authentication (you only enter a name). Hermet owns the session mechanism.

/// Name of the KV binding for sessions.
pub const KV: hermet::Kv = crate::bindings::SESSIONS;

/// The names of the sample authors (their posts come from the migrations). They are read-only.
pub const SAMPLE_AUTHORS: [&str; 3] = ["alice", "bob", "carol"];

/// The session value that holds the name to show (the user ID is random and not shown)
pub const NAME: &str = "name";

/// Accepted form of a demo user name (letters, digits, - and _, up to 32 characters).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
