//! A room's own check of its members' connections against the session store.
//!
//! The end of a session reaches a room through the record of the user's connections (`members.rs`). That path can
//! fail: the Gate could not tell the record, and nothing tried again. So a room does not rest on it alone. Before
//! it sends to a member's connection, or passes a message from one to a callback, it looks at when the connection's
//! session was last confirmed; if that is [`CHECK_EVERY_MS`] ago or more, it reads the two markers that end a session
//! from the session KV itself: the one a logout writes for the rooms (`ended_ref_key`) and the user's revocation
//! marker (`revoked_key`). A session that has ended is closed; one whose markers could not be read receives nothing
//! until a later read succeeds.
//!
//! The read is the Gate's own source: what makes a logout a logout is the marker in KV, whether or not the record
//! heard of it. KV gives no upper bound on how long a write takes to be seen at another location, so this check
//! gives none either: it is made every minute at most, and it sees what KV shows the room's location then.
//!
//! A room that sleeps neither sends nor receives, so nothing wakes it for this: the check is made when the room is
//! about to send to a member's connection, or has received a message from one.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    future::Future,
    pin::Pin,
    rc::Rc,
    task::Poll,
    time::Duration,
};

use worker::{console_warn, kv::KvStore, State};

/// A member's connection is checked again once its session was last confirmed this long ago: the Gate's read at the
/// handshake counts as the first confirmation.
pub(crate) const CHECK_EVERY_MS: u64 = 60_000;

/// The reads of one check are given this long. What has not answered by then counts as not read. Far below the 30
/// seconds after which the platform resets an object that holds its events back.
const CHECK_WITHIN_MS: u64 = 3_000;

/// After a check in which a read failed, the room does not read again for this long: each send would otherwise
/// hold the room's events back for up to [`CHECK_WITHIN_MS`] anew while KV does not answer.
///
/// The wait is one for the room, not one for each connection or key. What it covers: during it no connection of
/// the room is checked. A connection confirmed less than [`CHECK_EVERY_MS`] ago goes on receiving. A connection
/// that is due receives nothing, and nothing from it is passed on: the ones whose markers could not be read, and
/// also one that becomes due during the wait, whose markers nobody has tried to read. So one user's marker that
/// cannot be read can hold other members of the room back, for these 10 seconds at most after each failed read
/// (they are checked with the room's next read). One wait for the room, because one check reads the keys of all the
/// connections that are due in the same operations, a KV that fails one of them is likely to fail the next, and a
/// wait for each key would bring back what this constant is for: a room that waits for KV at each send. The
/// time is kept in the object's memory: an object that was evicted reads at its next send.
pub(crate) const CHECK_AGAIN_MS: u64 = 10_000;

/// KV reads up to 100 keys in one operation.
const KEYS_PER_READ: usize = 100;

/// What the read of one key gave.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Read {
    Absent,
    Present(String),
    /// The read failed, or did not answer in time
    Failed,
}

/// What a check says of one connection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Verdict {
    /// Both markers were read, and neither ends the session
    Valid,
    /// A marker ends the session
    Ended,
    /// A marker could not be read, and the one that could does not end the session
    Unknown,
}

/// The verdict on a connection of a session created at `created_ms`, from the read of the session's marker for the
/// rooms and the read of the user's revocation marker.
///
/// A marker that ends the session decides, also when the other could not be read. A revocation marker that is not
/// a time ends the session, as it does at the Gate (a broken marker must not let a revoked user through).
pub(crate) fn verdict(ended: &Read, revoked: &Read, created_ms: u64) -> Verdict {
    if matches!(ended, Read::Present(_)) {
        return Verdict::Ended;
    }
    if let Read::Present(marker) = revoked {
        if crate::revoked_by(marker, created_ms).unwrap_or(true) {
            return Verdict::Ended;
        }
    }
    if matches!(ended, Read::Failed) || matches!(revoked, Read::Failed) {
        return Verdict::Unknown;
    }
    Verdict::Valid
}

/// The earliest time of confirmation with which a connection still counts as checked at `now_ms`.
pub(crate) fn checked_since(now_ms: u64) -> u64 {
    now_ms.saturating_sub(CHECK_EVERY_MS - 1)
}

/// The keys one check reads for connections given as (the session's name in the record, the user tag): one key
/// for each session and one for each user, however many connections share them.
pub(crate) fn keys_of<'a>(
    connections: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<String> {
    let mut keys = BTreeSet::new();
    for (session, tag) in connections {
        keys.insert(crate::ended_ref_key(session));
        keys.insert(crate::revoked_key(tag));
    }
    keys.into_iter().collect()
}

/// What is known of `key` after the reads.
pub(crate) fn read_of(found: &HashMap<String, Read>, key: &str) -> Read {
    found.get(key).cloned().unwrap_or(Read::Failed)
}

/// Reads `keys` from the session KV, 100 in one operation, all operations at once, within [`CHECK_WITHIN_MS`]. A
/// key that is not in the answer was not read (`read_of` says `Failed` for it). Nothing here fails: a read that
/// fails is a key without an answer.
///
/// No other event of the room's object is delivered while this runs (`blockConcurrencyWhile`): a message that
/// arrives meanwhile is dealt with after the send this check belongs to, so the room's sends keep the order of
/// what caused them, and a callback is not interleaved with another at its send.
///
/// What that costs the room: everything that reaches it waits for this read: members' messages, handshakes, a
/// handler's send, the record's notices of a closing, the room's alarm. The wait is the time KV takes, and
/// [`CHECK_WITHIN_MS`] at most for one check however many keys it has: the operations are all begun at once and
/// share the one limit, so a check of 250 keys (three operations) is given the same 3 seconds as one of 2. (An
/// invocation has at most six connections waiting for their answer at once, and a seventh waits until one of
/// them is answered: Cloudflare's limit, 2026-12. If a bulk read counts as one of them, an operation from the
/// seventh on, which is more than 600 keys in one check, begins when an earlier one has answered, still within the
/// same limit. Keys not read by the limit are read at a later check.) After a check in which a read failed, the
/// room does not read for [`CHECK_AGAIN_MS`], so a KV that does not answer holds a room back for 3 seconds in
/// every 13 at most. A notice of a closing waits 10 seconds for a room (`members.rs`), so one that arrives during
/// a check is still confirmed.
///
/// `never_answers`: for Hermet's own tests (`stall-reads`): each operation is one that never answers.
pub(crate) async fn read_markers(
    state: &State,
    kv: Option<KvStore>,
    keys: Vec<String>,
    never_answers: bool,
) -> HashMap<String, Read> {
    let Some(kv) = kv else {
        return HashMap::new();
    };
    let reads = async move {
        let found: Rc<RefCell<HashMap<String, Read>>> = Rc::default();
        let mut waiting: Vec<Pin<Box<dyn Future<Output = ()>>>> = keys
            .chunks(KEYS_PER_READ)
            .map(|chunk| {
                let (kv, found, chunk) = (kv.clone(), found.clone(), chunk.to_vec());
                Box::pin(async move {
                    if never_answers {
                        return std::future::pending().await;
                    }
                    match kv.get_bulk(&chunk).text().await {
                        Ok(values) => {
                            let mut found = found.borrow_mut();
                            for key in chunk {
                                match values.get(&key) {
                                    Some(Some(text)) => {
                                        found.insert(key, Read::Present(text.clone()))
                                    }
                                    Some(None) => found.insert(key, Read::Absent),
                                    // Not in the answer: not read
                                    None => None,
                                };
                            }
                        }
                        Err(e) => console_warn!(
                            "WebSocket room: a read of {} session markers from KV failed: {e}",
                            chunk.len()
                        ),
                    }
                }) as Pin<Box<dyn Future<Output = ()>>>
            })
            .collect();
        let mut limit = Box::pin(worker::Delay::from(Duration::from_millis(CHECK_WITHIN_MS)));
        std::future::poll_fn(|cx| {
            waiting.retain_mut(|read| read.as_mut().poll(cx).is_pending());
            if waiting.is_empty() {
                return Poll::Ready(());
            }
            limit.as_mut().poll(cx)
        })
        .await;
        if !waiting.is_empty() {
            console_warn!("WebSocket room: {} read(s) of session markers from KV did not answer in {CHECK_WITHIN_MS} ms", waiting.len());
        }
        let found = found.borrow().clone();
        Ok(found)
    };
    match state.block_concurrency_while(reads).await {
        Ok(found) => found,
        Err(e) => {
            console_warn!(
                "WebSocket room: the read of session markers from KV could not be made: {e}"
            );
            HashMap::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn present(text: &str) -> Read {
        Read::Present(text.to_string())
    }

    #[test]
    fn what_the_two_markers_say() {
        use Verdict::*;
        // Neither marker is there
        assert_eq!(verdict(&Read::Absent, &Read::Absent, 1_000), Valid);
        // The session's own marker
        assert_eq!(verdict(&present("1"), &Read::Absent, 1_000), Ended);
        // A revocation at or after the session was created ends it; one before does not (the user logged in again)
        assert_eq!(verdict(&Read::Absent, &present("1000"), 1_000), Ended);
        assert_eq!(verdict(&Read::Absent, &present("2000"), 1_000), Ended);
        assert_eq!(verdict(&Read::Absent, &present("999"), 1_000), Valid);
        // A revocation marker that is not a time ends the session, as at the Gate
        assert_eq!(verdict(&Read::Absent, &present("not a time"), 1_000), Ended);
        // A read that failed: not known
        assert_eq!(verdict(&Read::Failed, &Read::Absent, 1_000), Unknown);
        assert_eq!(verdict(&Read::Absent, &Read::Failed, 1_000), Unknown);
        assert_eq!(verdict(&Read::Failed, &Read::Failed, 1_000), Unknown);
        assert_eq!(verdict(&Read::Failed, &present("999"), 1_000), Unknown);
        // A marker that ends the session decides, whatever the other read gave
        assert_eq!(verdict(&present("1"), &Read::Failed, 1_000), Ended);
        assert_eq!(verdict(&Read::Failed, &present("2000"), 1_000), Ended);
        // A connection kept without the time its session was created (0) is ended by any revocation
        assert_eq!(verdict(&Read::Absent, &present("5"), 0), Ended);
    }

    #[test]
    fn when_a_connection_counts_as_checked() {
        let now = 10_000_000;
        let since = checked_since(now);
        // Confirmed less than the interval ago
        assert!(now - (CHECK_EVERY_MS - 1) >= since);
        assert!(now >= since);
        // Confirmed the interval ago, or longer: checked again
        assert!(now - CHECK_EVERY_MS < since);
        assert!(0 < since);
        // A clock that has just started
        assert_eq!(checked_since(5), 0);
    }

    #[test]
    fn one_key_for_a_session_and_one_for_a_user() {
        // Three connections of one session (three tabs), a second session of the same user, and another user
        let keys = keys_of([
            ("s1", "u1"),
            ("s1", "u1"),
            ("s1", "u1"),
            ("s2", "u1"),
            ("s3", "u2"),
        ]);
        assert_eq!(
            keys,
            [
                "ended-ref:s1",
                "ended-ref:s2",
                "ended-ref:s3",
                "revoked:u1",
                "revoked:u2"
            ]
        );
        assert!(keys_of([]).is_empty());
    }

    #[test]
    fn a_key_without_an_answer_was_not_read() {
        let mut found = HashMap::new();
        found.insert("ended-ref:s1".to_string(), Read::Absent);
        found.insert("revoked:u1".to_string(), present("7"));
        assert_eq!(read_of(&found, "ended-ref:s1"), Read::Absent);
        assert_eq!(read_of(&found, "revoked:u1"), present("7"));
        assert_eq!(read_of(&found, "ended-ref:s2"), Read::Failed);
    }
}
