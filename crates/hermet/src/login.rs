//! Logging in with a one-time code sent by email (`EmailLogin`, `App::email_login`). The parts here are plain Rust, tested
//! natively: the address, the code, what is stored of it, and the SQL. The flow itself (the two forms) is in the runtime.
//!
//! 1. The visitor gives an email address in a form. The site sends a code of six digits to it.
//! 2. The visitor types the code into a second form, and a session starts.
//!
//! What holds:
//!
//! - **A code is used once and expires.** The statement that uses a login request removes it, so two answers at once
//!   cannot both use it. A request ends after [`LOGIN_MINUTES`] minutes (or the minutes the site gives).
//! - **Wrong codes are counted exactly.** A request takes [`LOGIN_CODE_TRIES`] answers; the statement that counts an
//!   answer is the one that checks the number. Wrong codes are also counted for the address and for the client, in each
//!   hour ([`LOGIN_WRONG_PER_HOUR`], with `Limit::exact`). A client at the limit gets 429 before the code is checked.
//! - **The answer does not say whether an address is a member.** The first form does the same for every address: it
//!   stores a request and sends a code. Who the address is, is asked only once its code was typed.
//! - **The code is not kept as it was sent.** What is stored is an HMAC-SHA256 of it under a secret of the Worker, which
//!   is not in the database. Six digits are a million values: a plain hash of them is undone at once.
//! - **The request is tied to the browser** by a cookie that holds a random ID; the database holds the SHA-256 of it.

/// The cookie that ties a login request to the browser that asked for it. Its value is a random ID (128 bits).
pub const LOGIN_COOKIE: &str = "__Host-hermet-login";

/// The name of this site's login cookie, as for the session's (`session_cookie`).
pub(crate) fn login_cookie() -> std::borrow::Cow<'static, str> {
    crate::session::cookie_at(LOGIN_COOKIE, crate::__base_path())
}
/// The digits of a code.
pub const LOGIN_CODE_DIGITS: usize = 6;
/// How many answers one login request takes. The one that makes this number, if wrong, removes the code.
pub const LOGIN_CODE_TRIES: u32 = 5;
/// How many codes are sent to one address in each hour of the clock. Past it the first form answers 429 with
/// `Retry-After`, for every address alike.
pub const LOGIN_CODES_PER_HOUR: u32 = 5;
/// Wrong codes per clock hour. A client at the limit must wait. For an address, a further wrong answer
/// removes the code it was typed for.
pub const LOGIN_WRONG_PER_HOUR: u32 = 10;
/// How long a code can be used, in minutes, unless the site gives another length (`EmailLogin::minutes`).
pub const LOGIN_MINUTES: u32 = 10;
/// The longest an address may be (RFC 5321: 254 characters).
pub const LOGIN_ADDRESS_MAX: usize = 254;

/// The kind of the answer a code is (`hermet_login_answers.kind`). Another way to answer a request gets another kind.
pub const LOGIN_KIND_CODE: &str = "code";

/// The tables of login requests, for the site's migrations (`db/migrations/<BINDING>/`). The database also needs the
/// table of the exact limit (`hermet::LIMITS_TABLE_SQL`).
///
/// - `hermet_logins`: one row per request, from the moment its code is sent until the code is used or wrong codes use
///   the request up. A request that expired cannot be answered, and its row stays until it is removed: by the first
///   form when the next code is asked for, and by the scheduled entry point at each run. `id` is the SHA-256 of the
///   ID in the cookie, `address` the address the code was sent to, `expires` the Unix second it ends, `tries` the
///   answers counted, `next` where to go after logging in when the form named a place.
/// - `hermet_login_answers`: what answers a request, one row per way (`kind`; a code today). `mac` is the HMAC-SHA256
///   of the answer under the Worker's secret. Removing the request ends every way to answer it.
pub const LOGIN_TABLES_SQL: &str = "CREATE TABLE hermet_logins (
  id TEXT PRIMARY KEY,
  address TEXT NOT NULL,
  expires INTEGER NOT NULL,
  tries INTEGER NOT NULL,
  next TEXT
);
CREATE TABLE hermet_login_answers (
  login TEXT NOT NULL,
  kind TEXT NOT NULL,
  mac TEXT NOT NULL,
  PRIMARY KEY (login, kind)
);
CREATE INDEX hermet_logins_expires ON hermet_logins (expires);
";

/// Removes the answers of requests that are over. ?1 now (Unix seconds). Run before [`LOGIN_SWEEP_SQL`]. The two run
/// where a code is asked for and in the scheduled entry point (`hermet::scheduled`).
pub const LOGIN_SWEEP_ANSWERS_SQL: &str = "DELETE FROM hermet_login_answers WHERE login IN (SELECT id FROM hermet_logins WHERE expires <= ?1)";
/// Removes the requests that are over. ?1 now (Unix seconds).
pub const LOGIN_SWEEP_SQL: &str = "DELETE FROM hermet_logins WHERE expires <= ?1";
/// Stores a request. ?1 the request's key, ?2 the address, ?3 the Unix second it ends, ?4 where to go after (or NULL).
pub const LOGIN_ASK_SQL: &str =
    "INSERT INTO hermet_logins (id, address, expires, tries, next) VALUES (?1, ?2, ?3, 0, ?4)";
/// Stores a way to answer a request. ?1 the request's key, ?2 the kind, ?3 the MAC.
pub const LOGIN_ANSWER_SQL: &str =
    "INSERT INTO hermet_login_answers (login, kind, mac) VALUES (?1, ?2, ?3)";
/// Counts one answer to a request that is not over and has answers left, and says whose it is. The check of the number
/// and the count are one statement: answers at the same moment cannot pass the number together. Nothing comes back for
/// a request that is unknown, over or out of answers. ?1 the request's key, ?2 now (Unix seconds), ?3 the answers a
/// request takes.
pub const LOGIN_TRY_SQL: &str = "UPDATE hermet_logins SET tries = tries + 1 WHERE id = ?1 AND expires > ?2 AND tries < ?3 RETURNING address, tries, next, expires";
/// Reads what answers a request in one way. ?1 the request's key, ?2 the kind.
pub const LOGIN_READ_ANSWER_SQL: &str =
    "SELECT mac FROM hermet_login_answers WHERE login = ?1 AND kind = ?2";
/// Uses a request: removes it and says so. Of two right answers at once, one gets the row back and the other nothing.
/// ?1 the request's key.
pub const LOGIN_USE_SQL: &str = "DELETE FROM hermet_logins WHERE id = ?1 RETURNING id";
/// Removes every way to answer a request. ?1 the request's key.
pub const LOGIN_DROP_ANSWERS_SQL: &str = "DELETE FROM hermet_login_answers WHERE login = ?1";

/// The address a visitor typed, as the flow uses it: without the spaces around it, in lower case. `None` when it is not
/// an address to send to: one `@` with something before it and a domain with a dot after it, no spaces or control
/// characters, at most [`LOGIN_ADDRESS_MAX`] characters.
///
/// Lower case, so that `Ada@Example.com` and `ada@example.com` are one member and one count. (The part before the `@`
/// may differ by case at some mail hosts; in practice none tell two people apart that way.) This is a check of the
/// shape only: whether the address exists is found by sending to it.
pub fn login_address(typed: &str) -> Option<String> {
    let address = typed.trim().to_lowercase();
    let (local, domain) = address.split_once('@')?;
    let shape_ok = !local.is_empty()
        && !domain.contains('@')
        && domain.split('.').count() >= 2
        && domain.split('.').all(|label| !label.is_empty())
        && address.chars().count() <= LOGIN_ADDRESS_MAX
        && !address.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"')
        });
    shape_ok.then_some(address)
}

/// A code from 16 random bytes: six digits, every value from `000000` to `999999` equally likely. The bytes are read
/// four at a time as a number; one that falls past the last whole million is skipped (taking it would make the first
/// values more likely). `None` when all four are skipped (about 1 time in 10^13): ask for 16 new bytes.
pub fn login_code_from(random: &[u8; 16]) -> Option<String> {
    // 2^32 = 4294 * 10^6 + 967296
    const WHOLE: u32 = 4_294_000_000;
    random
        .chunks_exact(4)
        .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
        .find(|n| *n < WHOLE)
        .map(|n| format!("{:06}", n % 1_000_000))
}

/// The code a visitor typed, as digits: spaces and hyphens are dropped (`123 456`, `123-456`), and the digits of other
/// scripts that a keyboard may give are not accepted. `None` unless six ASCII digits are left.
pub fn login_code_typed(typed: &str) -> Option<String> {
    let digits: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    (digits.len() == LOGIN_CODE_DIGITS && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(digits)
}

/// Whether a cookie's value has the form of a request's ID (22 characters of base64url, as `session_id_from` makes).
pub fn login_id_ok(id: &str) -> bool {
    id.len() == 22
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The key a request is stored under: the SHA-256 of the ID in the cookie, in hex. The database then holds nothing a
/// browser could send to answer a request.
pub fn login_request_key(id: &str) -> String {
    hermet_syntax::hex(&hermet_syntax::sha256(id.as_bytes()))
}

/// What is stored of an answer: HMAC-SHA256 under the Worker's secret, in hex, of the request's key, the kind and the
/// answer. The request's key is part of it, so the same code for two requests is stored as two values.
pub fn login_mac(secret: &str, request_key: &str, kind: &str, answer: &str) -> String {
    hermet_syntax::hex(&crate::hmac_sha256(
        secret.as_bytes(),
        format!("hermet login\n{request_key}\n{kind}\n{answer}").as_bytes(),
    ))
}

/// The code of one login request, given to the site's function that writes the email.
///
/// `{:?}` does not print the digits, so a debug line in a log does not hold a code. [`LoginCode::digits`] gives them.
#[derive(Clone, PartialEq, Eq)]
pub struct LoginCode {
    digits: String,
    minutes: u32,
}

impl std::fmt::Debug for LoginCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginCode")
            .field("digits", &crate::http::NOT_SHOWN)
            .field("minutes", &self.minutes)
            .finish()
    }
}

impl LoginCode {
    pub fn new(digits: String, minutes: u32) -> LoginCode {
        LoginCode { digits, minutes }
    }

    /// The six digits.
    pub fn digits(&self) -> &str {
        &self.digits
    }

    /// For how many minutes the code can be used.
    pub fn minutes(&self) -> u32 {
        self.minutes
    }
}

/// The email that carries a code: its subject and its text (plain text). The sender and the recipient are not the
/// function's to choose: the sender is the site's, the recipient the address that was typed.
///
/// `{:?}` prints neither the subject nor the text: the code is in the text, and a site can write it in the subject
/// as well. The fields are public and hold both.
#[derive(Clone, PartialEq, Eq)]
pub struct LoginMessage {
    pub subject: String,
    pub text: String,
}

impl std::fmt::Debug for LoginMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginMessage")
            .field("subject", &crate::http::NOT_SHOWN)
            .field("text", &crate::http::NOT_SHOWN)
            .finish()
    }
}

impl LoginMessage {
    pub fn new(subject: impl Into<String>, text: impl Into<String>) -> LoginMessage {
        LoginMessage {
            subject: subject.into(),
            text: text.into(),
        }
    }
}

/// Why the second form did not log the visitor in. The site's page for it says what to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeRefused {
    /// The code is not the one that was sent (or is not six digits). The visitor can type it again.
    Wrong,
    /// There is no code to answer any more: it expired, it was used, too many wrong codes were typed, or this browser
    /// did not ask for one. The visitor asks for a new code.
    Gone,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_trimmed_and_lower_case_or_refused() {
        assert_eq!(
            login_address("  Ada@Example.COM \n").as_deref(),
            Some("ada@example.com")
        );
        assert_eq!(
            login_address("a.b+tag@mail.example.co.jp").as_deref(),
            Some("a.b+tag@mail.example.co.jp")
        );
        for refused in [
            "",
            "ada",
            "@example.com",
            "ada@",
            "ada@example",
            "ada@@example.com",
            "ada@example..com",
            "ada@.com",
            "a da@example.com",
            "ada@exa mple.com",
            "ada@example.com,eve@example.com",
            "Ada <ada@example.com>",
            "ada@example.com\r\nBcc: eve@example.com",
        ] {
            assert_eq!(login_address(refused), None, "{refused:?}");
        }
        let long = format!("{}@example.com", "a".repeat(LOGIN_ADDRESS_MAX));
        assert_eq!(login_address(&long), None);
        let fits = format!(
            "{}@example.com",
            "a".repeat(LOGIN_ADDRESS_MAX - "@example.com".len())
        );
        assert_eq!(
            login_address(&fits).map(|a| a.len()),
            Some(LOGIN_ADDRESS_MAX)
        );
    }

    #[test]
    fn a_code_is_six_digits_and_a_number_past_the_last_whole_million_is_skipped() {
        let from = |numbers: [u32; 4]| {
            let mut bytes = [0u8; 16];
            for (i, n) in numbers.iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&n.to_be_bytes());
            }
            login_code_from(&bytes)
        };
        assert_eq!(from([0, 1, 2, 3]).as_deref(), Some("000000"));
        assert_eq!(from([123_456, 0, 0, 0]).as_deref(), Some("123456"));
        assert_eq!(from([4_293_999_999, 0, 0, 0]).as_deref(), Some("999999"));
        // Skipped: 4294000000 and above would make 000000 to 967295 more likely than the rest
        assert_eq!(from([4_294_000_000, 42, 0, 0]).as_deref(), Some("000042"));
        assert_eq!(
            from([u32::MAX, u32::MAX, u32::MAX, 7_000_001]).as_deref(),
            Some("000001")
        );
        assert_eq!(from([u32::MAX; 4]), None);
    }

    #[test]
    fn a_typed_code_is_six_ascii_digits_with_spaces_and_hyphens_dropped() {
        assert_eq!(login_code_typed(" 123 456\n").as_deref(), Some("123456"));
        assert_eq!(login_code_typed("123-456").as_deref(), Some("123456"));
        assert_eq!(login_code_typed("000000").as_deref(), Some("000000"));
        for refused in [
            "",
            "12345",
            "1234567",
            "12345a",
            "１２３４５６",
            "123456'--",
        ] {
            assert_eq!(login_code_typed(refused), None, "{refused:?}");
        }
    }

    #[test]
    fn what_is_stored_needs_the_secret_and_differs_per_request() {
        let key = login_request_key("AAAAAAAAAAAAAAAAAAAAAA");
        assert_eq!(key.len(), 64);
        assert!(!key.contains("AAAA"));
        let mac = login_mac("secret", &key, LOGIN_KIND_CODE, "123456");
        assert_eq!(mac.len(), 64);
        assert!(!mac.contains("123456"));
        assert_eq!(mac, login_mac("secret", &key, LOGIN_KIND_CODE, "123456"));
        assert_ne!(mac, login_mac("other", &key, LOGIN_KIND_CODE, "123456"));
        assert_ne!(mac, login_mac("secret", &key, LOGIN_KIND_CODE, "123457"));
        assert_ne!(
            mac,
            login_mac(
                "secret",
                &login_request_key("BAAAAAAAAAAAAAAAAAAAAA"),
                LOGIN_KIND_CODE,
                "123456"
            )
        );
        assert_ne!(mac, login_mac("secret", &key, "link", "123456"));
    }

    #[test]
    fn debug_prints_neither_the_code_nor_the_email() {
        let code = LoginCode::new("482913".to_string(), 10);
        let shown = format!("{code:?} {:#?}", code);
        assert!(!shown.contains("482913"), "{shown}");
        assert!(shown.contains("minutes: 10"), "{shown}");
        let message = LoginMessage::new("Your code is 482913", "Your code:\n\n482913\n");
        let shown = format!("{message:?} {:#?} {:?}", message, Some(&message));
        assert!(
            !shown.contains("482913") && !shown.contains("Your code"),
            "{shown}"
        );
        // What the site's function and Hermet read is unchanged
        assert_eq!(code.digits(), "482913");
        assert_eq!(message.subject, "Your code is 482913");
    }

    #[test]
    fn the_id_in_the_cookie_has_the_form_of_a_session_id() {
        assert!(login_id_ok(&crate::session_id_from(&[7; 16])));
        for refused in [
            "",
            "short",
            "AAAAAAAAAAAAAAAAAAAAA!",
            "AAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            assert!(!login_id_ok(refused), "{refused:?}");
        }
    }

    // The statements against SQLite are run by the sample's test on hermet dev (examples/login/tests/local.mjs); here,
    // that each names the two tables as the migration makes them
    #[test]
    fn the_statements_name_the_tables_of_the_migration() {
        assert!(
            LOGIN_TABLES_SQL.contains("CREATE TABLE hermet_logins (")
                && LOGIN_TABLES_SQL.contains("CREATE TABLE hermet_login_answers (")
        );
        assert!(LOGIN_TABLES_SQL
            .contains("CREATE INDEX hermet_logins_expires ON hermet_logins (expires);"));
        for sql in [LOGIN_SWEEP_SQL, LOGIN_ASK_SQL, LOGIN_TRY_SQL, LOGIN_USE_SQL] {
            assert!(sql.contains("hermet_logins"), "{sql}");
        }
        for sql in [
            LOGIN_SWEEP_ANSWERS_SQL,
            LOGIN_ANSWER_SQL,
            LOGIN_READ_ANSWER_SQL,
            LOGIN_DROP_ANSWERS_SQL,
        ] {
            assert!(sql.contains("hermet_login_answers"), "{sql}");
        }
    }
}
