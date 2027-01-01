//! Session rules (plan 7.3, D9, D28). They also run outside Workers, so they are tested natively.
//!
//! A session ID is an unguessable random value (128 bits). The contents live in KV.
//! The cookie holds "user tag.session ID.key number.expiry.MAC". The user tag is the first 16 bytes of the SHA-256 of the user ID;
//! the user ID string itself is not put in the cookie (but it is not a secret; see `user_tag`). With the tag, the Gate can read the session, the logout marker, and the marker that revoked that user,
//! all three in parallel at once (plan 7.3).
//!
//! The MAC is made with one of the site's session keys (secrets, `HERMET_SESSION_KEY_<number>`), over the tag, the
//! ID and the expiry. The Gate checks it before it reads or writes anything for the cookie: a value this site did not
//! issue reaches neither the session store nor the record of a user's WebSocket connections. The expiry is the
//! session's own (Unix seconds, as at login; a session is not extended), so a cookie whose session has expired is
//! refused there too, before anything is read (Issue #322). The form of before, without the expiry
//! ("user tag.session ID.key number.MAC", from 2026-12-13), is still read, so that nobody logs in again: the Gate
//! reads the session store for it as before.

/// The session cookie name. With `__Host-`, the browser accepts it only with Secure, Path=/, and no Domain
/// (other subdomains cannot overwrite it).
pub const SESSION_COOKIE: &str = "__Host-hermet-session";

/// The name of this site's session cookie: [`SESSION_COOKIE`], with a part made from the base path on a site that has one.
/// Two sites under one host then have a cookie each. It keeps them from replacing each other's; it is no wall between them: a
/// browser sends both cookies to both.
pub(crate) fn session_cookie() -> std::borrow::Cow<'static, str> {
    cookie_at(SESSION_COOKIE, crate::__base_path())
}

pub(crate) fn cookie_at(name: &'static str, base: &str) -> std::borrow::Cow<'static, str> {
    match base {
        "" => name.into(),
        base => (name.to_string() + &hermet_syntax::base_path::cookie_suffix(base)).into(),
    }
}

/// Limit on the total size of settings in a session (`Session::value`) (bytes). It is read every time a page opens, so keep it small.
pub const SESSION_VALUES_LIMIT: usize = 2048;

/// Turns 16 random bytes into an ID string (base64url, 22 characters).
pub fn session_id_from(bytes: &[u8; 16]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(22);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(T[((acc >> bits) & 63) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(T[((acc << (6 - bits)) & 63) as usize] as char);
    }
    out
}

/// Whether an ID from a cookie has the form Hermet creates (22 base64url characters). If not, KV is not read.
pub fn valid_session_id(id: &str) -> bool {
    id.len() == 22
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// The version of how sessions are protected (plan 7.3). Written into stored sessions; the Gate does not accept anything older than the current version.
///
/// Raise it when the way sessions or markers are protected changes (for example, how long markers are kept, how expiry is decided, how cookies map to KV).
/// Sessions and markers of a previous version left in KV do not get the new protection, so raising the version makes all previous-version sessions fail
/// (users log in once more after the version is raised).
/// - 1: the form without a version (until 2026-11-18). Revocation and logout markers expired with the TTL in effect at the time
/// - 2: markers are kept for the TTL limit (400 days) (2026-11-18)
/// - 3: the cookie carries a MAC, and the Gate reads nothing for a cookie without one of the site's (2026-12-13). A
///   session of version 2 has no cookie that is accepted
pub const SESSION_FORMAT_VERSION: u32 = 3;

/// Whether to accept the version of a stored session. The earlier form without a version (0) is refused as an old version too.
pub fn session_version_ok(version: u32) -> bool {
    version == SESSION_FORMAT_VERSION
}

/// The session TTL limit (days). `Sessions::ttl_days` cannot be longer than this.
pub const SESSION_TTL_MAX_DAYS: u32 = 400;

/// How long revocation markers (`revoked:`) and logout markers (`ended:`) are kept (seconds). The limit, not the currently configured TTL.
/// When markers were kept for the current TTL, shortening the TTL, revoking, and then lengthening the TTL again after the marker expired
/// brought the revoked session back to life (fixed 2026-11-18 after a review comment). No session lives longer than the limit, so
/// a session created before a marker always expires before the marker, however the settings change.
pub fn marker_ttl_secs() -> u64 {
    SESSION_TTL_MAX_DAYS as u64 * 24 * 3600
}

/// Until when the end of a session is kept where the session store did not show the session (Unix milliseconds):
/// the record of the user's WebSocket connections refuses a registration of it until then.
///
/// The session's own expiry is not known there. What is known: it was created before now, and no session lasts
/// longer than the limit of the TTL. So this is now plus the limit, not now plus the configured TTL: a session
/// created under a longer TTL than the one configured at its logout would otherwise outlast the end, and be given
/// permission again if a later deploy configured the longer TTL again (the same reasoning as [`marker_ttl_secs`]).
pub fn unseen_end_until_ms(now_ms: u64) -> u64 {
    now_ms.saturating_add(marker_ttl_secs() * 1000)
}

/// Whether a session has expired (plan 7.3, D37).
///
/// It expires at the earlier of the stored expiry (`expires`, Unix seconds, set by the TTL at creation) and "creation time + currently configured TTL".
/// If the configured TTL is shortened, sessions created earlier also expire after that length.
/// Revocation markers are kept for the limit (`marker_ttl_secs`), so however the TTL changes, an old session never passes after its marker is gone.
/// If `expires` or `created` is 0, it is treated as expired (sessions without expiry are never created. Before, 0 was accepted as "no expiry".
/// Now that there is a protection version, there is no reason to read the old form. 2026-11-18).
pub fn session_expired(expires_secs: u64, created_ms: u64, ttl_secs: u64, now_secs: u64) -> bool {
    if expires_secs == 0 || created_ms == 0 {
        return true;
    }
    expires_secs.min(created_ms / 1000 + ttl_secs) <= now_secs
}

/// The user tag (the first 16 bytes of the SHA-256 of the user ID, as 22 base64url characters).
/// Put in the cookie, and also used as the key of the marker that revokes that user (`revoked:<tag>`). The user ID string itself is not in the cookie, but
/// this is an unkeyed hash, so it is not a secret: if IDs are sequential numbers or email addresses, anyone who can see the cookie can recover them by brute force
/// (the cookie is HttpOnly, so only the user or someone who can observe the traffic can see it). If it must be secret, use an HMAC with a secret.
pub fn user_tag(user_id: &str) -> String {
    let digest = hermet_syntax::sha256(format!("hermet-user:{user_id}").as_bytes());
    let mut head = [0u8; 16];
    head.copy_from_slice(&digest[..16]);
    session_id_from(&head)
}

/// The name a session goes by where its WebSocket connections are recorded and closed: the first 16 bytes of a
/// SHA-256 of the session ID, as 22 base64url characters. The ID itself is the credential and is not written there;
/// this name cannot be turned back into it, and it is no cookie's value.
pub fn session_ref(id: &str) -> String {
    let digest = hermet_syntax::sha256(format!("hermet-session-ref:{id}").as_bytes());
    let mut head = [0u8; 16];
    head.copy_from_slice(&digest[..16]);
    session_id_from(&head)
}

/// What a session cookie's value holds, by its form alone ([`parse_session_cookie`]). Nothing is known of who made
/// it until [`SessionCookie::made_with`] has said so, and the expiry is not to be relied on before that either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionCookie<'a> {
    /// The user tag
    pub tag: &'a str,
    /// The session ID
    pub id: &'a str,
    /// The number of the session key the MAC names
    pub key: u32,
    /// The session's expiry (Unix seconds), signed with the rest. `None`: a cookie of the form of before, which has
    /// none
    pub expires: Option<u64>,
    mac: &'a str,
}

impl SessionCookie<'_> {
    /// Whether the cookie's MAC is the one this key makes for its tag, ID, key number and expiry (or, in the form of
    /// before, for its tag, ID and key number): whether this site issued the value. The comparison takes the same
    /// time wherever the two differ.
    pub fn made_with(&self, key: &str) -> bool {
        let made = match self.expires {
            Some(expires) => session_cookie_mac(key, self.key, self.tag, self.id, expires),
            None => session_cookie_mac_before(key, self.key, self.tag, self.id),
        };
        made.len() == self.mac.len()
            && made
                .bytes()
                .zip(self.mac.bytes())
                .fold(0u8, |differs, (a, b)| differs | (a ^ b))
                == 0
    }

    /// Whether the expiry the cookie carries has come (at `now_secs`, Unix seconds): the session cannot be used, and
    /// nothing is read for it. A session expires at its expiry, as [`session_expired`] has it. A cookie of the form
    /// of before carries no expiry: `false`, and the session store decides. Ask only once [`Self::made_with`] said
    /// the site issued the value.
    pub fn expired(&self, now_secs: u64) -> bool {
        self.expires.is_some_and(|expires| expires <= now_secs)
    }
}

/// The MAC of a session cookie: the first 16 bytes of the HMAC-SHA256 of the key number, the user tag, the session
/// ID and the session's expiry (Unix seconds) under a session key, as 22 base64url characters. `key` is the secret's
/// value ([`hermet_syntax::session_key_value`]). The text it is made over starts with another name than the form of
/// before has, so that a MAC of one form is never one of the other.
pub fn session_cookie_mac(
    key: &str,
    key_number: u32,
    tag: &str,
    id: &str,
    expires_secs: u64,
) -> String {
    let mac = hermet_syntax::hmac_sha256(
        key.as_bytes(),
        format!("hermet-session-cookie-2:{key_number}:{tag}.{id}.{expires_secs}").as_bytes(),
    );
    hermet_syntax::base64url(&mac[..16])
}

/// The MAC of a cookie of the form of before (no expiry; issued from 2026-12-13 until Issue #322), read until those
/// cookies have expired. No cookie of this form is made any more.
fn session_cookie_mac_before(key: &str, key_number: u32, tag: &str, id: &str) -> String {
    let mac = hermet_syntax::hmac_sha256(
        key.as_bytes(),
        format!("hermet-session-cookie:{key_number}:{tag}.{id}").as_bytes(),
    );
    hermet_syntax::base64url(&mac[..16])
}

/// The cookie value (`user tag.session ID.key number.expiry.MAC`), made with the session key of that number.
/// `expires_secs` is the session's expiry as stored (Unix seconds).
pub fn session_cookie_value(
    tag: &str,
    id: &str,
    key_number: u32,
    key: &str,
    expires_secs: u64,
) -> String {
    format!(
        "{tag}.{id}.{key_number}.{expires_secs}.{}",
        session_cookie_mac(key, key_number, tag, id, expires_secs)
    )
}

/// The expiry of a cookie, as Hermet writes it: a positive whole number of seconds in decimal, without a leading
/// zero, of at most 12 digits (later than any session can last for a long time to come).
fn expiry_digits(text: &str) -> Option<u64> {
    if text.is_empty()
        || text.len() > 12
        || text.starts_with('0')
        || !text.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

/// Splits a cookie value into its parts: five (`tag.ID.key number.expiry.MAC`), or the four of the form of before
/// (`tag.ID.key number.MAC`). `None` if the form is wrong: nothing is read for it. The form says nothing of who made
/// the value; [`SessionCookie::made_with`] does.
pub fn parse_session_cookie(value: &str) -> Option<SessionCookie<'_>> {
    let parts: Vec<&str> = value.splitn(6, '.').collect();
    let (tag, id, key, expires, mac) = match parts[..] {
        [tag, id, key, mac] => (tag, id, key, None, mac),
        [tag, id, key, expires, mac] => (tag, id, key, Some(expiry_digits(expires)?), mac),
        _ => return None,
    };
    if !valid_session_id(tag) || !valid_session_id(id) || !valid_session_id(mac) {
        return None;
    }
    Some(SessionCookie {
        tag,
        id,
        key: hermet_syntax::session_key_digits(key)?,
        expires,
        mac,
    })
}

/// Whether the marker that revoked the user (the `revoked:` value: the revocation time in Unix milliseconds) refuses this session.
/// Sessions created before the marker (including the same time) are refused. Also refused if the marker value cannot be read as a time
/// (a broken marker must not let a revoked user through. Fixed 2026-11-18 after a review comment).
/// When it cannot be read, `Err(())` is returned so the caller can log it.
pub fn revoked_by(marker: &str, created_ms: u64) -> Result<bool, ()> {
    marker
        .trim()
        .parse::<u64>()
        .map(|at| created_ms <= at)
        .map_err(|_| ())
}

/// The KV key of the marker that revoked all of a user's sessions (`revoke_user`; plan 7.3, D37).
pub fn revoked_key(tag: &str) -> String {
    format!("revoked:{tag}")
}

/// The KV key.
pub fn session_key(id: &str) -> String {
    format!("session:{id}")
}

/// The KV key of the marker for an ID that was logged out (or discarded on logging in again) (plan 7.3).
///
/// Kept under a key separate from the stored session (`session:<ID>`). KV has no conditional writes, so
/// if saving settings (read, then write back) overlaps with a logout, the deleted session can be written back.
/// The marker is under a separate key, so a write-back does not erase it, and an ID with a marker is not accepted.
pub fn ended_key(id: &str) -> String {
    format!("ended:{id}")
}

/// The KV key of the marker that says "this session has ended" to a WebSocket room, by the session's name in the
/// record of the user's connections ([`session_ref`]), which is what a room keeps of a session: a room does not have
/// the ID. Written before the logout marker on a site whose Worker has Hermet's two WebSocket classes, and kept as
/// long ([`marker_ttl_secs`]); a room reads it before it sends to a member's connection it has not checked for a
/// minute.
pub fn ended_ref_key(session_ref: &str) -> String {
    format!("ended-ref:{session_ref}")
}

/// Whether setting keys and values are within the rules (keys are alphanumerics and `- _ : .`, up to 64 characters; up to 2 KB total).
pub fn session_values_ok(values: &[(String, String)]) -> bool {
    let key_ok = |k: &str| {
        !k.is_empty()
            && k.len() <= 64
            && k.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_:.".contains(&c))
    };
    let size: usize = values.iter().map(|(k, v)| k.len() + v.len()).sum();
    size <= SESSION_VALUES_LIMIT && values.iter().all(|(k, _)| key_ok(k))
}

/// Why `SessionCtl::set` does not write.
#[derive(Debug, PartialEq, Eq)]
pub enum SetRefused {
    /// `start` ran earlier in this request: the values belong in `start`, which makes the session's one write
    AfterStart,
    /// No session to change: a guest, or the cookie's session was ended in this request
    NotLoggedIn,
}

/// Which session `SessionCtl::set` changes: the one of the request's cookie, when it is still the visitor's.
///
/// - `started`: `start` made a session in this request. Refused whoever the visitor was: that session was written a
///   moment ago, and its values go in `start`.
/// - `cookie_retired`: `end` (or a `start` whose new session was ended again) retired the cookie's ID in this request.
/// - `id`, `logged_in`: the cookie's ID, and whether it was accepted as a session.
pub fn set_target(
    started: bool,
    cookie_retired: bool,
    id: Option<&str>,
    logged_in: bool,
) -> Result<&str, SetRefused> {
    if started {
        return Err(SetRefused::AfterStart);
    }
    match (id, logged_in && !cookie_retired) {
        (Some(id), true) => Ok(id),
        _ => Err(SetRefused::NotLoggedIn),
    }
}

#[cfg(test)]
mod tests {
    /// Two sites under one host have a session cookie and a login cookie each (Issue #625), and a site without a base path keeps
    /// its names. Written out: another name would log every visitor out.
    #[test]
    fn the_cookies_are_named_by_the_base_path() {
        let names = |base| {
            crate::with_base_path(base, || {
                (
                    super::session_cookie().into_owned(),
                    crate::login::login_cookie().into_owned(),
                )
            })
        };
        assert_eq!(
            names(""),
            ("__Host-hermet-session".into(), "__Host-hermet-login".into())
        );
        assert_eq!(
            names("/blog"),
            (
                "__Host-hermet-session-8caafe4386f95803".into(),
                "__Host-hermet-login-8caafe4386f95803".into()
            )
        );
        assert_ne!(names("/a/b"), names("/a-b"));
        assert!(crate::Cookie::new(&names("/blog").0, "x").is_some());
    }

    #[test]
    fn set_changes_the_cookies_session_and_no_other() {
        // Logged in, nothing else happened: the cookie's session
        assert_eq!(set_target(false, false, Some("id1"), true), Ok("id1"));
        // After start, for a guest and for someone logged in alike: the values belong in start
        assert_eq!(
            set_target(true, false, None, false),
            Err(SetRefused::AfterStart)
        );
        assert_eq!(
            set_target(true, true, Some("id1"), true),
            Err(SetRefused::AfterStart)
        );
        // A guest; a cookie that was not accepted; a session ended in this request
        assert_eq!(
            set_target(false, false, None, false),
            Err(SetRefused::NotLoggedIn)
        );
        assert_eq!(
            set_target(false, false, Some("id1"), false),
            Err(SetRefused::NotLoggedIn)
        );
        assert_eq!(
            set_target(false, true, Some("id1"), true),
            Err(SetRefused::NotLoggedIn)
        );
    }

    use super::*;

    /// The end of a session KV did not show is kept for the limit of a session's TTL, whatever TTL is configured:
    /// longer than any session created before it can last.
    #[test]
    fn how_long_the_end_of_an_unseen_session_is_kept() {
        let now_ms = 1_800_000_000_000;
        let until_ms = unseen_end_until_ms(now_ms);
        assert_eq!(until_ms, now_ms + 400 * 24 * 3600 * 1000);
        // A session created just before, under the longest TTL there is, has expired by then: at any configured TTL
        let (created_ms, expires_secs) = (
            now_ms - 1,
            (now_ms - 1) / 1000 + SESSION_TTL_MAX_DAYS as u64 * 24 * 3600,
        );
        for ttl_days in [1, 30, SESSION_TTL_MAX_DAYS as u64] {
            assert!(
                session_expired(
                    expires_secs,
                    created_ms,
                    ttl_days * 24 * 3600,
                    until_ms / 1000
                ),
                "{ttl_days}"
            );
        }
        assert_eq!(unseen_end_until_ms(u64::MAX), u64::MAX);
    }

    #[test]
    fn the_marker_a_room_reads() {
        let id = "0123456789abcdef0123456789abcdef";
        let name = session_ref(id);
        assert_eq!(ended_ref_key(&name), format!("ended-ref:{name}"));
        // The key does not carry the ID, and is no key of the two the Gate reads for the ID
        assert!(!ended_ref_key(&name).contains(id));
        assert_ne!(ended_ref_key(&name), ended_key(&name));
    }

    #[test]
    fn broken_revoke_marker_rejects() {
        // A valid marker: sessions created before it (including the same time) are refused, those created after pass
        assert_eq!(revoked_by("1000", 999), Ok(true));
        assert_eq!(revoked_by("1000", 1000), Ok(true));
        assert_eq!(revoked_by(" 1000\n", 1001), Ok(false));
        // An unreadable marker is Err (the caller refuses). It must not pass through
        for bad in [
            "",
            " ",
            "abc",
            "-1",
            "1.5",
            "1e3",
            "１０００",
            "18446744073709551616",
            "1000 2000",
        ] {
            assert_eq!(revoked_by(bad, 1), Err(()), "{bad:?}");
        }
    }

    #[test]
    fn ids() {
        let id = session_id_from(&[0u8; 16]);
        assert_eq!(id, "AAAAAAAAAAAAAAAAAAAAAA");
        assert!(valid_session_id(&id));
        let id = session_id_from(&[255u8; 16]);
        assert_eq!(id.len(), 22);
        assert!(valid_session_id(&id));
        assert_ne!(session_id_from(&[1u8; 16]), session_id_from(&[2u8; 16]));
        for bad in [
            "",
            "short",
            "AAAAAAAAAAAAAAAAAAAAA=",
            "AAAAAAAAAAAAAAAAAAAAAAA",
            "AAAAAAAAAAAAAAAAAAAA/A",
            "a b",
        ] {
            assert!(!valid_session_id(bad), "{bad}");
        }
        assert_eq!(session_key("abc"), "session:abc");
        // Protection version: only the current version is accepted. The earlier form without a version (0) and the previous version (1) are refused
        assert!(session_version_ok(SESSION_FORMAT_VERSION));
        assert!(!session_version_ok(0));
        assert!(!session_version_ok(1));
        assert!(!session_version_ok(2));
        assert!(!session_version_ok(SESSION_FORMAT_VERSION + 1));
        // Shortened TTL: created with 30 days, setting changed to 7 days the next day. Expires 7 days after creation, before the stored expiry (30 days later)
        let day = 24 * 3600;
        let created = 1_000_000u64;
        let expires = created + 30 * day;
        assert!(!session_expired(
            expires,
            created * 1000,
            7 * day,
            created + 6 * day
        ));
        assert!(session_expired(
            expires,
            created * 1000,
            7 * day,
            created + 7 * day
        ));
        assert!(session_expired(
            expires,
            created * 1000,
            7 * day,
            created + 8 * day
        ));
        // Lengthening the TTL does not let it live past the stored expiry
        assert!(session_expired(
            created + 7 * day,
            created * 1000,
            30 * day,
            created + 8 * day
        ));
        // A session with expires or created set to 0 is treated as expired (never passes as having no expiry)
        assert!(session_expired(expires, 0, 7 * day, created + day));
        assert!(session_expired(0, created * 1000, 7 * day, created + day));
        assert!(session_expired(0, 0, 7 * day, 0));
        // Revocation markers outlive every session. Even if the TTL is shortened, the user revoked, and the TTL lengthened again before or after the marker expires:
        // the marker is kept for the limit, so when it expires, every session created before it has expired, for any combination of TTLs
        let max = SESSION_TTL_MAX_DAYS as u64;
        for issued_ttl in [1, 7, 30, max] {
            for ttl_after_revoke in [1, 7, 30, max] {
                for revoke_after in [0, 1, 3, 6, 29] {
                    let r = created + revoke_after * day;
                    let marker_gone = r + marker_ttl_secs();
                    // The TTL at check time is the value changed after revocation (shortened, then lengthened again, etc.)
                    assert!(
                        session_expired(created + issued_ttl * day, created * 1000, ttl_after_revoke * day, marker_gone),
                        "issued {issued_ttl} / later {ttl_after_revoke} / revoke after {revoke_after}"
                    );
                }
            }
        }
        // The sequence from the review: issued with 30 days -> on day 1, set to 7 days and revoke -> on day 9, set back to 30 days.
        // Before, the marker disappeared on day 8 and the session passed on days 9–30. Now the marker stays until day 401, so the marker refuses it
        let r = created + day;
        assert!(r + marker_ttl_secs() > created + 30 * day);
        // The tag has a fixed length, and the user ID cannot be read from it
        let tag = user_tag("alice");
        assert_eq!(tag, user_tag("alice"));
        assert_ne!(tag, user_tag("bob"));
        assert!(valid_session_id(&tag) && !tag.contains("alice"));
    }

    /// The cookie is "user tag.ID.key number.expiry.MAC", and only the key of that number makes its MAC, over all of
    /// the other parts.
    #[test]
    fn the_cookie_and_its_mac() {
        let (tag, id) = (user_tag("alice"), session_id_from(&[9u8; 16]));
        let (key, other) = (
            hermet_syntax::session_key_value(&[1u8; 32]),
            hermet_syntax::session_key_value(&[2u8; 32]),
        );
        let expires = 1_800_000_000;
        let value = session_cookie_value(&tag, &id, 1, &key, expires);
        let cookie = parse_session_cookie(&value).expect("the form Hermet makes");
        assert_eq!(
            (cookie.tag, cookie.id, cookie.key, cookie.expires),
            (tag.as_str(), id.as_str(), 1, Some(expires))
        );
        let mac = session_cookie_mac(&key, 1, &tag, &id, expires);
        assert_eq!(value, format!("{tag}.{id}.1.{expires}.{mac}"));
        assert!(cookie.made_with(&key) && !cookie.made_with(&other) && !cookie.made_with(""));
        // Another tag, another ID, another key number or another expiry under the same MAC is not this site's value:
        // a later expiry cannot be written into a cookie
        for forged in [
            format!("{}.{id}.1.{expires}.{mac}", user_tag("bob")),
            format!("{tag}.{}.1.{expires}.{mac}", session_id_from(&[8u8; 16])),
            format!("{tag}.{id}.2.{expires}.{mac}"),
            format!("{tag}.{id}.1.{}.{mac}", expires + 1),
            format!("{tag}.{id}.1.{}.{mac}", expires - 1),
            format!("{tag}.{id}.1.{mac}"),
        ] {
            let forged = parse_session_cookie(&forged).expect("the form is right");
            assert!(!forged.made_with(&key), "{forged:?}");
        }
        // A MAC that differs in its last character only
        let last = if mac.ends_with('A') { "B" } else { "A" };
        let near = format!("{tag}.{id}.1.{expires}.{}{last}", &mac[..21]);
        assert!(!parse_session_cookie(&near).unwrap().made_with(&key));
        // The key of number 2 makes another value for the same session, and each is read with its own key
        let second = session_cookie_value(&tag, &id, 2, &other, expires);
        assert_ne!(second, value);
        assert!(parse_session_cookie(&second)
            .is_some_and(|c| c.key == 2 && c.made_with(&other) && !c.made_with(&key)));
        // Forms that are not read: no MAC, a part missing or added, a number or an expiry in another form
        let a = "AAAAAAAAAAAAAAAAAAAAAA";
        for bad in [
            String::new(),
            a.to_string(),
            format!("{a}.{a}"),
            format!("{a}.{a}.1"),
            format!("{a}.{a}.1."),
            format!("{a}.{a}..{a}"),
            format!("{a}.{a}.0.{a}"),
            format!("{a}.{a}.01.{a}"),
            format!("{a}.{a}.10000.{a}"),
            format!("{a}.{a}.+1.{a}"),
            format!("{a}.{a}.1.1.{a}.x"),
            format!("x.{a}.1.{a}"),
            format!("{a}.x.1.{a}"),
            format!("{a}.{a}.1.{a}A"),
            format!("{a}.{a}.1..{a}"),
            format!("{a}.{a}.1.0.{a}"),
            format!("{a}.{a}.1.01.{a}"),
            format!("{a}.{a}.1.+1.{a}"),
            format!("{a}.{a}.1.-1.{a}"),
            format!("{a}.{a}.1.1e9.{a}"),
            format!("{a}.{a}.1.1000000000000.{a}"),
            format!("{a}.{a}.1.1.x"),
        ] {
            assert!(parse_session_cookie(&bad).is_none(), "{bad}");
        }
    }

    /// The form of before (no expiry) is still read with its own MAC, and carries no expiry: the session store
    /// decides for it. A MAC of one form is not one of the other.
    #[test]
    fn the_cookie_of_before() {
        let (tag, id) = (user_tag("alice"), session_id_from(&[9u8; 16]));
        let key = hermet_syntax::session_key_value(&[1u8; 32]);
        let before = format!(
            "{tag}.{id}.1.{}",
            session_cookie_mac_before(&key, 1, &tag, &id)
        );
        let cookie = parse_session_cookie(&before).expect("the form of before");
        assert_eq!((cookie.key, cookie.expires), (1, None));
        assert!(cookie.made_with(&key) && !cookie.expired(u64::MAX));
        // The MAC of before with an expiry added, and the MAC of now without its expiry, are not this site's values
        let mac_before = session_cookie_mac_before(&key, 1, &tag, &id);
        assert!(
            !parse_session_cookie(&format!("{tag}.{id}.1.1800000000.{mac_before}"))
                .unwrap()
                .made_with(&key)
        );
        let mac_now = session_cookie_mac(&key, 1, &tag, &id, 1_800_000_000);
        assert!(!parse_session_cookie(&format!("{tag}.{id}.1.{mac_now}"))
            .unwrap()
            .made_with(&key));
    }

    /// A cookie has expired at its expiry, as a stored session does (`session_expired`): from that second on.
    #[test]
    fn a_cookie_expires_with_its_session() {
        let (tag, id) = (user_tag("alice"), session_id_from(&[9u8; 16]));
        let key = hermet_syntax::session_key_value(&[1u8; 32]);
        let (created_ms, expires) = (1_800_000_000_000, 1_800_086_400);
        let value = session_cookie_value(&tag, &id, 1, &key, expires);
        let cookie = parse_session_cookie(&value).unwrap();
        for now in [expires - 86_400, expires - 1, expires, expires + 1] {
            assert_eq!(
                cookie.expired(now),
                session_expired(expires, created_ms, 86_400, now),
                "{now}"
            );
        }
        assert!(!cookie.expired(expires - 1) && cookie.expired(expires));
    }

    #[test]
    fn values() {
        assert!(session_values_ok(&[(
            "default_rev:minpo".into(),
            "2026-04".into()
        )]));
        assert!(session_values_ok(&[]));
        assert!(!session_values_ok(&[("a b".into(), "x".into())]));
        assert!(!session_values_ok(&[("".into(), "x".into())]));
        assert!(!session_values_ok(&[(
            "k".into(),
            "x".repeat(SESSION_VALUES_LIMIT)
        )]));
    }
}
