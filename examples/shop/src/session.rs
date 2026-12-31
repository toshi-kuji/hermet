//! Login rules for the sample. This is not real authentication (you only enter a name).
//! Hermet owns the session mechanism (ID, cookie, storage in KV). This file decides only the name format and the member type.

use hermet::Member;

use crate::members::{REGULAR, VIP};

/// Binding name of the session KV namespace.
pub const KV: hermet::Kv = crate::bindings::SESSIONS;

/// The format accepted as a sample user name (letters, digits, - and _, up to 32 characters).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Sample rule: the name vip is VIP; any other name is REGULAR.
pub fn member_for(name: &str) -> Member {
    if name == "vip" {
        VIP
    } else {
        REGULAR
    }
}
