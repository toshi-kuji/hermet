//! The record of one member's WebSocket connections: what the class `HermetWebSocketRegistry` keeps, and what it
//! decides from it. The rules alone, without the Durable Object: `members.rs` stores a [`Record`] in the object of
//! a user and carries its notices to the rooms.
//!
//! Permission to connect is given here, once for each connection. The Gate registers a handshake before it calls
//! the site's function ([`Record::register`]); the room asks before it accepts the connection, which uses the
//! registration up ([`Record::use_registration`]). The end of a session ([`Record::end_session`]), the revocation of
//! a user ([`Record::revoke`]) and the closing of a user's connections in one room ([`Record::disconnect`]) go
//! through the same record, so each of them is in an order with every registration and with every question of a
//! room: no clock decides between them.
//!
//! The record lists, for each session, the rooms in which a connection of it can be, and the end of the session
//! tells those rooms. A room leaves the list when the session's last connection in it closes ([`Record::leave`]), so
//! the list, the size of the record and the work of a logout follow the rooms a session is in now, not every room
//! it was ever in. A room that is not taken out (the room did not say it: a version of before, a call that failed, a
//! connection whose close never came; or a use came after its look) is taken out when the session connects to it
//! again and leaves it, and stays until the session expires when it does not.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How long a registration is good for, from the registration through the site's function to the room opening the
/// socket: 30 seconds.
pub const REGISTRATION_MS: u64 = 30_000;

/// How long an operation ID is good for, from the time in it: 24 hours.
pub const OPERATION_ID_MS: u64 = 24 * 3600 * 1000;

/// How far ahead of the record's clock the time in an operation ID may be: 60 seconds.
pub const OPERATION_ID_AHEAD_MS: u64 = 60_000;

/// The record's alarm tries a notice again after 5 seconds, then after twice as long each time, up to once an hour.
pub const RETRY_FIRST_MS: u64 = 5_000;
pub const RETRY_MAX_MS: u64 = 3_600_000;

/// The record's alarm writes the user's time of revocation to the session store again 2 seconds after a write that
/// failed, then after twice as long each time, up to once an hour ([`RETRY_MAX_MS`]). KV takes one write a second
/// to a key, so the first interval is longer than that.
pub const STORE_RETRY_FIRST_MS: u64 = 2_000;

/// How long after a revocation by a Gate that writes the session store itself (a version from before the record
/// wrote it) the record writes the user's latest time there once more: 5 seconds. That Gate's write is outside the
/// record's order; this write puts the latest time back if it arrived after a later one. It is one write
/// ([`Record::repair_from`]): a write of that Gate's that arrives later still is not put right by it.
pub const STORE_AFTER_GATE_MS: u64 = 5_000;

/// How many ends of sessions the session store did not show one record keeps at most ([`Record::end_unseen_session`]).
///
/// Such an end comes from a logout with a cookie the site issued whose session KV does not show at the Gate's
/// location: a session created elsewhere a moment ago, or one that ended or expired and was dropped from KV. (A
/// value the site did not issue reaches no record: the Gate checks the cookie's MAC first. A cookie whose signed
/// expiry has passed reaches none either.) The record cannot tell these apart. An end whose cookie carries the
/// session's expiry (the form from Issue #322) is kept until that expiry; one from a cookie of the form of before is
/// kept for as long as a session can last. Their number is bounded here all the same, so that what a record holds of
/// them is 64 entries of about 100 bytes at most however many of a user's cookies are sent to a logout: a user's old
/// cookies (each login gives one), copied before their logout, can each be sent again until they expire. A member's
/// own logouts of this kind are few (it takes a logout within the time KV needs to show a login made elsewhere, or a
/// logout sent with a cookie whose session has already ended).
pub const UNSEEN_ENDS_MAX: usize = 64;

/// The number of a use that the record does not know: a room's place in a list written by a version that kept no
/// numbers. No room says that it saw a number this high, so such a place does not leave by [`Record::leave`].
pub const UNKNOWN_USE: u64 = u64::MAX;

/// Why the end of a session is not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndRefused {
    /// The record holds [`UNSEEN_ENDS_MAX`] ends of sessions the session store did not show already, and this is
    /// another one. Nothing was written
    Full,
}

/// A room: the ID of its route and its name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RoomRef {
    pub route: String,
    pub room: String,
}

/// The state of the closing of connections: what `end_with_disconnect`, `revoke_user_with_disconnect` and
/// `disconnect_member` answer with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Closing {
    /// Every room has stopped sending to and accepting messages from the covered connections
    /// and refuses covered handshakes in progress. A socket may still be awaiting a close reply.
    Complete,
    /// The operation is fixed and saved, and a room's confirmation is still missing. A connection that was given
    /// permission before can still be sent to until its room confirms. No new permission is given meanwhile.
    Pending,
    /// The time until which the record tried has come without a room's confirmation. Nothing is sent to what the
    /// operation covers, since the sessions have expired; that the sockets are closed was not confirmed. There is
    /// nothing more to do.
    ExpiredUnconfirmed,
    /// The end of the session is not known to have reached the record of the user's connections: the record could
    /// not be called, or its answer did not arrive, on each of Hermet's tries within the call. **Nothing is
    /// guaranteed to try again from here**: the record may not have the closing. It may also have it (an answer can
    /// be lost): then the record goes on by itself, as with `Pending`. The site calls again, with the value the call
    /// gave (`retry_session_disconnect`), until the answer is another one.
    ///
    /// Until the record has it, what ends a connection of the session is its room's own check against the session
    /// store: before a room sends to a member's connection, or passes on a message from it, it reads the session's
    /// markers if the session was last confirmed a minute ago or more, and closes the connection of a session that
    /// has ended. That check has no fixed upper bound in time: a room reads what KV shows at its location, and KV
    /// names no time by which a write is seen everywhere.
    ///
    /// Answered by `end_with_disconnect` and `retry_session_disconnect`. `revoke_user_with_disconnect` and
    /// `disconnect_member` answer an error in this case, and are called again under the same operation ID.
    Unrecorded,
}

/// Why a connection is closed by Hermet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// The session ended: a logout, a login that ended the earlier session, `revoke_user`
    SessionEnded,
    /// The site took the member out of the room (`disconnect_member`)
    Removed,
}

/// What a room is told: close these connections of the user, refuse one of them that arrives late, then confirm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// The number of this closing in the record: what the room's confirmation is reported under
    pub closing: u64,
    pub room: RoomRef,
    /// The sessions it covers; `None` for every session of the user
    pub sessions: Option<Vec<String>>,
    /// The connections from a registration up to this number
    pub number: u64,
    /// Until when the room refuses a connection it covers that arrives late: the time by which the registrations
    /// already given must be accepted
    pub refuse_until_ms: u64,
    pub reason: Reason,
}

/// A registration: permission for one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registered {
    pub number: u64,
    /// The time by which the room must have accepted the connection
    pub deadline_ms: u64,
}

/// Why no permission to connect is given, or why a registration does not open a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refused {
    /// The session was ended, or the user's sessions from before a time were revoked and this one is from before it
    SessionEnded,
    /// The session has expired
    SessionExpired,
    /// The record has no registration of this number for this route
    Unknown,
    /// The registration has opened a connection already
    Used,
    /// The registration was made void: the user was taken out of a room of the route
    Void,
    /// The registration's 30 seconds are over
    Late,
}

/// Why an operation ID is not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationRefused {
    /// Not a UUIDv7
    NotAnId,
    /// The time in the ID is ahead: by more than 60 seconds, or, on a Worker without the record of the user's
    /// revocations, at all
    Ahead,
    /// The ID is past its 24 hours: the operation it named is no longer kept, and nothing was closed
    Expired,
    /// The ID named another operation of this user before: another room, or a revocation
    Conflict,
}

impl std::fmt::Display for OperationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            OperationRefused::NotAnId => "the operation ID is not a UUIDv7",
            OperationRefused::Ahead => "the time in the operation ID is ahead: by more than 60 seconds, or, on a Worker without the record of the user's revocations, at all",
            OperationRefused::Expired => "the operation ID has expired: it is past its 24 hours",
            OperationRefused::Conflict => "the operation ID is in conflict: it named another operation of this user before",
        })
    }
}

/// The time in a UUIDv7 (Unix milliseconds), or `None` for text that is not one: 36 characters in the 8-4-4-4-12
/// form, version 7, variant `10`.
pub fn uuid_v7_time_ms(id: &str) -> Option<u64> {
    let b = id.as_bytes();
    if b.len() != 36 || b[14] != b'7' || !matches!(b[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B') {
        return None;
    }
    let mut time = 0u64;
    for (i, &c) in b.iter().enumerate() {
        match i {
            8 | 13 | 18 | 23 => {
                if c != b'-' {
                    return None;
                }
            }
            _ => {
                let digit = (c as char).to_digit(16)? as u64;
                // The first 48 bits: 8 digits, a hyphen, 4 digits
                if i < 13 {
                    time = time << 4 | digit;
                }
            }
        }
    }
    Some(time)
}

/// A UUIDv7 of this time, from 10 random bytes.
pub fn uuid_v7(now_ms: u64, random: &[u8; 10]) -> String {
    let mut bytes = [0u8; 16];
    bytes[..6].copy_from_slice(&now_ms.to_be_bytes()[2..]);
    bytes[6..].copy_from_slice(random);
    bytes[6] = 0x70 | (bytes[6] & 0x0f);
    bytes[8] = 0x80 | (bytes[8] & 0x3f);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The time of an operation ID, when the ID is one the record accepts at `now_ms`.
pub(crate) fn operation_time(id: &str, now_ms: u64) -> Result<u64, OperationRefused> {
    let time = uuid_v7_time_ms(id).ok_or(OperationRefused::NotAnId)?;
    if time > now_ms + OPERATION_ID_AHEAD_MS {
        return Err(OperationRefused::Ahead);
    }
    // The time until which an ID is accepted and the time from which the record may drop it are the same one
    if now_ms >= time + OPERATION_ID_MS {
        return Err(OperationRefused::Expired);
    }
    Ok(time)
}

/// The time of an operation ID that names a revocation on a Worker without the record, when the ID is accepted
/// there at `now_ms`: as [`operation_time`], and the time in the ID is not ahead of `now_ms` at all.
///
/// Nothing keeps the operation on such a Worker. A call under the ID leaves a marker that is at or after the time
/// in the ID, and that stands for "a call under this ID wrote it" only if every call writes a time at or after the
/// ID's. A call writes the time it is made at, so the ID's time has to be behind it: with an ID 30 seconds ahead,
/// the first call's marker would be before the ID's time, and a call again would write a new time over it.
pub(crate) fn operation_time_without_record(
    id: &str,
    now_ms: u64,
) -> Result<u64, OperationRefused> {
    let time = operation_time(id, now_ms)?;
    if time > now_ms {
        return Err(OperationRefused::Ahead);
    }
    Ok(time)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SessionRecord {
    /// Unix milliseconds. 0 for a session the record first heard of at its end
    created_ms: u64,
    /// The last time at which the session can be used, Unix milliseconds
    expires_ms: u64,
    ended: bool,
    /// The rooms in which a registration of this session was used: where a connection of it can be. A room leaves
    /// the list when it says that the session's last connection in it closed ([`Record::leave`])
    rooms: Vec<RoomRef>,
    /// For each of `rooms`, at the same place: the number the last use of a registration in that room was given
    /// ([`Record::use_registration`]). A version from before 2026-12-14 does not know the field and writes the record
    /// without it; a list that does not match `rooms` is then read as unknown numbers ([`UNKNOWN_USE`]), and such a
    /// room stays until a use there gives it a number again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    entered: Vec<u64>,
    /// The record first heard of this session at an end the session store did not show a session for
    /// ([`Record::end_unseen_session`]). `expires_ms` is then the expiry the cookie carried, or, for a cookie of the
    /// form of before, the latest a session can last. These are the entries [`UNSEEN_ENDS_MAX`] counts
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unseen: bool,
}

impl SessionRecord {
    /// Gives `entered` one number for each room. A list that does not match the rooms was not written by this
    /// version: every room in it gets [`UNKNOWN_USE`].
    fn number_rooms(&mut self) {
        if self.entered.len() != self.rooms.len() {
            self.entered = vec![UNKNOWN_USE; self.rooms.len()];
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Registration {
    session: String,
    route: String,
    deadline_ms: u64,
    used: bool,
    void: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum OperationKind {
    /// `revoke_user`: the time of the revocation, fixed at the first call
    Revoke { at_ms: u64 },
    /// `disconnect_member` in this room
    Disconnect { room: RoomRef },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Operation {
    kind: OperationKind,
    /// The registrations up to this number are what the operation covers: fixed at the first call
    number: u64,
    /// The time in the operation ID
    time_ms: u64,
}

/// A write of the user's latest time of revocation to the session store that is still to be done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Store {
    /// How often the write failed
    attempts: u32,
    /// From when the record's alarm writes
    next_try_ms: u64,
}

/// Whose closing a notice belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Origin {
    /// The end of this session (a logout, a login that ended it)
    Session(String),
    /// The operation of this ID (`revoke_user`, `disconnect_member`)
    Operation(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Open {
    notice: Notice,
    origin: Origin,
    /// The record's alarm tries the notice again (the end of a session). `false`: the site tries again, under the
    /// same operation ID (`disconnect_member`)
    by_alarm: bool,
    /// The alarm tries until then
    until_ms: u64,
    attempts: u32,
    next_try_ms: u64,
    /// The time came without the room's confirmation: nothing is tried any more
    expired: bool,
}

/// The record of one user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    // Older records acquire their tag on the next named request. An alarm may have only an opaque ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) owner_tag: Option<String>,
    /// The last number given out: to a registration, and to each use of one in a room. One count for both, so that
    /// the numbers of uses go up with every call that the record carries out, and no version writes the count back
    /// to an earlier value (a version from before 2026-12-14 gives numbers to registrations alone, from the same
    /// count). A registration's number says no more than that it came after those with lower numbers
    last: u64,
    /// The latest time of a revocation (`revoke_user`), Unix milliseconds. It does not go back
    revoked_at_ms: Option<u64>,
    sessions: BTreeMap<String, SessionRecord>,
    registrations: BTreeMap<u64, Registration>,
    operations: BTreeMap<String, Operation>,
    /// The closings a room has not confirmed
    open: Vec<Open>,
    last_closing: u64,
    /// The time of revocation the record wrote to the session store and the store took (Unix milliseconds). `None`:
    /// the record has written none. It says nothing of what a Gate wrote there itself
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stored_ms: Option<u64>,
    /// The write of `revoked_at_ms` to the session store that is still to be done; `None` when there is none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    store: Option<Store>,
    /// From when the record writes `revoked_at_ms` to the session store once more, after a Gate of an older version
    /// wrote the store itself. Apart from `store`: a write of the record's that the store takes meanwhile does not
    /// end it, since that Gate's write can still arrive after it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repair_ms: Option<u64>,
    /// What tells this record apart from the user's records before and after it: a random number, given at the first
    /// use of a registration that the record numbers. When a record holds nothing, its object deletes it, and the
    /// next one counts from 0 again, so the number of a use alone does not say which record gave it. A room says both
    /// when it says that a session left ([`Record::leave`]), and a record does not act on another record's number. A
    /// version from before 2026-12-14 writes the record without it: the next use gives the record a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lifetime: Option<u64>,
}

/// The number a record gave a use of a registration, with the record's [`Record::lifetime`](Record): what the room
/// keeps with the connection, and says when the session leaves the room. `number` 0: not known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entered {
    pub number: u64,
    pub lifetime: u64,
}

/// What an operation fixed, and what there is to do for it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixed {
    /// The notices to carry to rooms now
    pub notices: Vec<Notice>,
    /// The state when none of them is confirmed
    pub state: Closing,
}

/// What a revocation fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revoked {
    /// The time of this operation's revocation: the one fixed at its first call
    pub at_ms: u64,
    /// The user's latest time of revocation: what the session store is to hold. It is never earlier than `at_ms`
    pub latest_ms: u64,
    pub fixed: Fixed,
}

impl Record {
    pub(crate) fn knows_session(&self, id: &str) -> bool {
        self.sessions.contains_key(id)
    }

    /// Registers a handshake of a session, before the site's function runs. The registration is good for one
    /// connection on this route, for 30 seconds.
    pub fn register(
        &mut self,
        now_ms: u64,
        session: &str,
        created_ms: u64,
        expires_ms: u64,
        route: &str,
    ) -> Result<Registered, Refused> {
        if self.sessions.get(session).is_some_and(|s| s.ended)
            || self.revoked_at_ms.is_some_and(|at| created_ms <= at)
        {
            return Err(Refused::SessionEnded);
        }
        if expires_ms <= now_ms {
            return Err(Refused::SessionExpired);
        }
        // Registrations from different deployments can carry different TTLs. Keep the rooms
        // until the last connection can expire, whichever registration came first.
        let known = self
            .sessions
            .entry(session.to_string())
            .or_insert(SessionRecord {
                created_ms,
                expires_ms,
                ended: false,
                rooms: Vec::new(),
                entered: Vec::new(),
                unseen: false,
            });
        known.expires_ms = known.expires_ms.max(expires_ms);
        self.last += 1;
        let deadline_ms = now_ms + REGISTRATION_MS;
        self.registrations.insert(
            self.last,
            Registration {
                session: session.to_string(),
                route: route.to_string(),
                deadline_ms,
                used: false,
                void: false,
            },
        );
        Ok(Registered {
            number: self.last,
            deadline_ms,
        })
    }

    /// A room's question before it accepts a connection: uses the registration up. From here on the record knows
    /// that a connection of the session can be in this room. Answers the number of this use (higher than that of
    /// every call the record carried out before it, and lower than that of every one after it) and the record's
    /// lifetime. `fresh`: the lifetime the record takes when it has none yet (random, not 0).
    pub fn use_registration(
        &mut self,
        now_ms: u64,
        number: u64,
        room: &RoomRef,
        fresh: u64,
    ) -> Result<Entered, Refused> {
        let registration = self
            .registrations
            .get_mut(&number)
            .filter(|r| r.route == room.route)
            .ok_or(Refused::Unknown)?;
        if registration.void {
            // Made void by the end of its session, or by the closing of the user's connections in a room
            let ended = self
                .sessions
                .get(&registration.session)
                .is_some_and(|session| session.ended);
            return Err(if ended {
                Refused::SessionEnded
            } else {
                Refused::Void
            });
        }
        if registration.used {
            return Err(Refused::Used);
        }
        if now_ms > registration.deadline_ms {
            return Err(Refused::Late);
        }
        let session = self
            .sessions
            .get_mut(&registration.session)
            .ok_or(Refused::Unknown)?;
        registration.used = true;
        self.last += 1;
        session.number_rooms();
        match session.rooms.iter().position(|known| known == room) {
            Some(at) => session.entered[at] = self.last,
            None => {
                session.rooms.push(room.clone());
                session.entered.push(self.last);
            }
        }
        let lifetime = *self.lifetime.get_or_insert(fresh.max(1));
        Ok(Entered {
            number: self.last,
            lifetime,
        })
    }

    /// A room says that no connection of the session is left in it, and that none is being accepted, and that it
    /// saw the use numbered `upto` in the record of `lifetime` ([`Record::use_registration`]): the session's last
    /// connection there closed. The room leaves the session's list when no later use was made there, and the end of
    /// the session tells it nothing. Returns whether the record changed.
    ///
    /// A number of another record (one that held nothing and was deleted, or a record a version from before
    /// 2026-12-14 wrote back) changes nothing: its count began at another time, and the room's message can arrive
    /// late, after a use of this record was given the same number.
    ///
    /// Why a later use keeps the room: the room says this after it looked, and a use the record carries out after
    /// that look can be for a connection the room is about to accept. Every use the record carried out before the
    /// look was the room's own question about a connection that it then accepted (and that has closed since) or
    /// refused, and the room saw its answer: the room asks the record itself, and does not say this while an answer
    /// is still on its way. Uses are numbered in the order the record carries them out, so a use numbered above
    /// `upto` is one that can have come after the look.
    ///
    /// A session that has ended is left as it is: its end has fixed the rooms it tells already.
    pub fn leave(&mut self, session: &str, room: &RoomRef, upto: u64, lifetime: u64) -> bool {
        if self.lifetime != Some(lifetime) {
            return false;
        }
        let Some(known) = self.sessions.get_mut(session).filter(|known| !known.ended) else {
            return false;
        };
        known.number_rooms();
        let Some(at) = known.rooms.iter().position(|r| r == room) else {
            return false;
        };
        if known.entered[at] > upto {
            return false;
        }
        known.rooms.remove(at);
        known.entered.remove(at);
        true
    }

    /// The rooms the record lists for a session: for Hermet's own tests.
    #[cfg(test)]
    pub fn rooms_of(&self, session: &str) -> Vec<RoomRef> {
        self.sessions
            .get(session)
            .map(|known| known.rooms.clone())
            .unwrap_or_default()
    }

    /// The latest time by which a registration among these must be accepted, or `now_ms` when none is left.
    fn latest_deadline(&self, now_ms: u64, covered: impl Fn(u64, &Registration) -> bool) -> u64 {
        self.registrations
            .iter()
            .filter(|(number, r)| covered(**number, r))
            .map(|(_, r)| r.deadline_ms)
            .fold(now_ms, u64::max)
    }

    fn add_closing(
        &mut self,
        notice: Notice,
        origin: Origin,
        by_alarm: bool,
        until_ms: u64,
        now_ms: u64,
    ) -> Notice {
        self.last_closing += 1;
        let notice = Notice {
            closing: self.last_closing,
            ..notice
        };
        // The first try is the call's own, right after the record is saved. The alarm comes 5 seconds later: it
        // carries a notice whose call ended before carrying it, and after a failed try the time is set from there
        self.open.push(Open {
            notice: notice.clone(),
            origin,
            by_alarm,
            until_ms,
            attempts: 0,
            next_try_ms: now_ms + RETRY_FIRST_MS,
            expired: false,
        });
        notice
    }

    // Keep retry ownership with the original operation. Confirmation, however, covers every
    // pending session end in scope, including an end initiated by a different request.
    fn fixed(&self, origin: &Origin) -> Fixed {
        let cutoff = match origin {
            Origin::Operation(id) => self.operations.get(id).and_then(|op| match op.kind {
                OperationKind::Revoke { at_ms } => Some(at_ms),
                OperationKind::Disconnect { .. } => None,
            }),
            Origin::Session(_) => None,
        };
        self.fixed_at(origin, cutoff)
    }

    fn fixed_at(&self, origin: &Origin, cutoff: Option<u64>) -> Fixed {
        let mut state = Closing::Complete;
        let mut notices = Vec::new();
        for open in &self.open {
            let own = &open.origin == origin;
            let covered = own
                || open
                    .notice
                    .sessions
                    .as_ref()
                    .is_some_and(|ids| match origin {
                        Origin::Session(id) => ids.contains(id),
                        Origin::Operation(_) => cutoff.is_some_and(|at| {
                            ids.iter().any(|id| {
                                self.sessions
                                    .get(id)
                                    .is_some_and(|session| session.created_ms <= at)
                            })
                        }),
                    });
            if !covered {
                continue;
            }
            if !open.expired {
                state = Closing::Pending;
                if own {
                    notices.push(open.notice.clone());
                }
            } else if state == Closing::Complete {
                state = Closing::ExpiredUnconfirmed;
            }
        }
        Fixed { notices, state }
    }

    // Caller-supplied IDs require an exact answer on retry. Never evict a live ID for a new one.
    pub(crate) fn accepts_operation(&self, id: &str, now: u64) -> bool {
        self.operations.contains_key(id)
            || self
                .operations
                .values()
                .filter(|op| now < op.time_ms.saturating_add(OPERATION_ID_MS))
                .count()
                < 256
    }

    // Every transport retry carries the original time. Once the marker covers it, only
    // the outstanding deliveries of that operation can still need work.
    pub(crate) fn revoke_automatic(
        &mut self,
        now_ms: u64,
        id: &str,
        at_ms: u64,
    ) -> Result<Revoked, OperationRefused> {
        if let Some(latest_ms) = self.revoked_at_ms.filter(|latest| *latest >= at_ms) {
            operation_time(id, now_ms)?;
            let fixed = self.fixed_at(&Origin::Operation(id.to_string()), Some(at_ms));
            return Ok(Revoked {
                at_ms,
                latest_ms,
                fixed,
            });
        }
        let revoked = self.revoke(now_ms, id, at_ms)?;
        self.operations.remove(id);
        Ok(revoked)
    }

    // The request still knows its cutoff after the transport ID has been dropped and
    // delivery has reloaded the record. A later revocation may have a different cutoff.
    pub(crate) fn revocation_closing(&self, operation: &str, at_ms: u64) -> Closing {
        self.fixed_at(&Origin::Operation(operation.to_string()), Some(at_ms))
            .state
    }

    /// The end of a session. No registration is given for it from here on, its registrations that were not used are
    /// void, and every room in which one was used is to close its connections. Called again for the same session,
    /// it fixes nothing new and answers with what is still to confirm.
    ///
    /// Keep the end through the latest expiry reported by a handshake or a known logout. A retry
    /// can extend that retention without changing the rooms or registrations the closing covers.
    pub fn end_session(&mut self, now_ms: u64, session: &str, expires_ms: u64) -> Fixed {
        let origin = Origin::Session(session.to_string());
        let known = self
            .sessions
            .entry(session.to_string())
            .or_insert(SessionRecord {
                created_ms: 0,
                expires_ms,
                ended: false,
                rooms: Vec::new(),
                entered: Vec::new(),
                unseen: false,
            });
        known.expires_ms = known.expires_ms.max(expires_ms);
        if known.ended {
            return self.fixed(&origin);
        }
        known.ended = true;
        let (rooms, expires_ms) = (known.rooms.clone(), known.expires_ms);
        for registration in self
            .registrations
            .values_mut()
            .filter(|r| r.session == session && !r.used)
        {
            registration.void = true;
        }
        let refuse_until_ms = self.latest_deadline(now_ms, |_, r| r.session == session);
        for room in rooms {
            let notice = Notice {
                closing: 0,
                room,
                sessions: Some(vec![session.to_string()]),
                number: self.last,
                refuse_until_ms,
                reason: Reason::SessionEnded,
            };
            self.add_closing(
                notice,
                origin.clone(),
                true,
                expires_ms.max(refuse_until_ms),
                now_ms,
            );
        }
        self.fixed(&origin)
    }

    /// The end of a session the session store did not show at the Gate's location (a logout with such a cookie).
    /// The session may exist all the same: created elsewhere a moment ago, and shown by KV at another location,
    /// where a handshake of it can still come. So the end is recorded like any other, and a registration that
    /// comes after it is refused, as one that came before it is made void or closed.
    ///
    /// - A session the record has seen (a registration, or an earlier end): [`Record::end_session`], with the
    ///   expiry the record has.
    /// - A session it has not seen: a new entry, ended, kept until `until_ms`. With `signed`, `until_ms` is the
    ///   session's own expiry, which the cookie carried under the site's MAC (Issue #322): no registration of the
    ///   session can be given after it, so the end is kept until then and no longer. Without it, the session's own
    ///   expiry is not known (a cookie of the form of before), and the end is never kept for less than a session
    ///   can last from now ([`crate::unseen_end_until_ms`]: the limit of a session's TTL, not the configured one;
    ///   the configured TTL can change between deploys). The record does not rely on the time it is given then,
    ///   because a Gate of before 2026-12-12 gives now plus the configured TTL, and such a Gate can run beside this
    ///   record while a deploy is under way. There is no room to tell: no registration of it was used.
    /// - [`EndRefused::Full`] when that entry would be one more than [`UNSEEN_ENDS_MAX`]. Nothing is changed: the
    ///   caller must not answer that the session has ended.
    pub fn end_unseen_session(
        &mut self,
        now_ms: u64,
        session: &str,
        until_ms: u64,
        signed: bool,
    ) -> Result<Fixed, EndRefused> {
        if let Some(known) = self.sessions.get(session) {
            // The fallback for an unknown session tells us nothing about this one's lifetime.
            return Ok(self.end_session(now_ms, session, known.expires_ms));
        }
        // What a prune would drop does not count (the record is pruned when it is saved, not when it is read)
        if self
            .sessions
            .values()
            .filter(|s| s.unseen && now_ms <= s.expires_ms)
            .count()
            >= UNSEEN_ENDS_MAX
        {
            return Err(EndRefused::Full);
        }
        // The session's own expiry when the cookie carried it; otherwise not for less than a session can last,
        // whatever the caller gave
        let until_ms = if signed {
            until_ms
        } else {
            until_ms.max(crate::unseen_end_until_ms(now_ms))
        };
        self.sessions.insert(
            session.to_string(),
            SessionRecord {
                created_ms: 0,
                expires_ms: until_ms,
                ended: true,
                rooms: Vec::new(),
                entered: Vec::new(),
                unseen: true,
            },
        );
        Ok(self.fixed(&Origin::Session(session.to_string())))
    }

    /// The state of the closing of an operation (`revoke_user`, `disconnect_member`), read after its notices were
    /// carried.
    pub fn operation_closing(&self, operation: &str) -> Closing {
        self.fixed(&Origin::Operation(operation.to_string())).state
    }

    /// What is still to confirm of a session's end, for a retry of the confirmation alone. A session the record does
    /// not know as ended has nothing to confirm here.
    pub fn session_closing(&self, session: &str) -> Fixed {
        self.fixed(&Origin::Session(session.to_string()))
    }

    /// The revocation of the user's sessions, under an operation ID. The first call fixes the time of the revocation
    /// and the number of the last registration; a call with the same ID goes on with those, and ends nothing that
    /// came after them.
    pub fn revoke(
        &mut self,
        now_ms: u64,
        operation: &str,
        at_ms: u64,
    ) -> Result<Revoked, OperationRefused> {
        let time_ms = operation_time(operation, now_ms)?;
        let origin = Origin::Operation(operation.to_string());
        if let Some(known) = self.operations.get(operation) {
            let OperationKind::Revoke { at_ms } = known.kind else {
                return Err(OperationRefused::Conflict);
            };
            return Ok(Revoked {
                at_ms,
                latest_ms: self.revoked_at_ms.unwrap_or(at_ms).max(at_ms),
                fixed: self.fixed(&origin),
            });
        }
        // The latest time of revocation does not go back
        let latest_ms = self.revoked_at_ms.map_or(at_ms, |latest| latest.max(at_ms));
        self.revoked_at_ms = Some(latest_ms);
        self.operations.insert(
            operation.to_string(),
            Operation {
                kind: OperationKind::Revoke { at_ms },
                number: self.last,
                time_ms,
            },
        );
        // The sessions from before the time, which have not ended yet
        let mut by_room: BTreeMap<RoomRef, Vec<String>> = BTreeMap::new();
        let mut until_ms = now_ms;
        let mut covered = Vec::new();
        for (id, session) in self
            .sessions
            .iter_mut()
            .filter(|(_, s)| !s.ended && s.created_ms <= at_ms)
        {
            session.ended = true;
            until_ms = until_ms.max(session.expires_ms);
            covered.push(id.clone());
            for room in &session.rooms {
                by_room.entry(room.clone()).or_default().push(id.clone());
            }
        }
        for registration in self
            .registrations
            .values_mut()
            .filter(|r| covered.contains(&r.session) && !r.used)
        {
            registration.void = true;
        }
        let refuse_until_ms = self.latest_deadline(now_ms, |_, r| covered.contains(&r.session));
        for (room, sessions) in by_room {
            let notice = Notice {
                closing: 0,
                room,
                sessions: Some(sessions),
                number: self.last,
                refuse_until_ms,
                reason: Reason::SessionEnded,
            };
            self.add_closing(
                notice,
                origin.clone(),
                true,
                until_ms.max(refuse_until_ms),
                now_ms,
            );
        }
        Ok(Revoked {
            at_ms,
            latest_ms,
            fixed: self.fixed(&origin),
        })
    }

    /// The closing of the user's connections in one room, under an operation ID. The first call fixes the number of
    /// the last registration, and makes void the registrations of the route up to it that were not used; both are
    /// part of the record from the same change. A call with the same ID goes on with the number that was fixed.
    pub fn disconnect(
        &mut self,
        now_ms: u64,
        operation: &str,
        room: &RoomRef,
    ) -> Result<Fixed, OperationRefused> {
        let time_ms = operation_time(operation, now_ms)?;
        let origin = Origin::Operation(operation.to_string());
        if let Some(known) = self.operations.get(operation) {
            return match &known.kind {
                OperationKind::Disconnect { room: first } if first == room => {
                    Ok(self.fixed(&origin))
                }
                _ => Err(OperationRefused::Conflict),
            };
        }
        let number = self.last;
        self.operations.insert(
            operation.to_string(),
            Operation {
                kind: OperationKind::Disconnect { room: room.clone() },
                number,
                time_ms,
            },
        );
        // The room is not known at a registration: an attempt of the user's to connect to another room of the
        // route at this moment is refused once
        for registration in self
            .registrations
            .values_mut()
            .filter(|r| r.route == room.route && !r.used)
        {
            registration.void = true;
        }
        let refuse_until_ms = self.latest_deadline(now_ms, |_, r| r.route == room.route);
        let notice = Notice {
            closing: 0,
            room: room.clone(),
            sessions: None,
            number,
            refuse_until_ms,
            reason: Reason::Removed,
        };
        self.add_closing(
            notice,
            origin.clone(),
            false,
            time_ms + OPERATION_ID_MS,
            now_ms,
        );
        Ok(self.fixed(&origin))
    }

    /// A revocation of time `at_ms` is to be in the session store. `true`: the session store has to be written (it
    /// is not known to hold a time at or after `at_ms`), and the write stays in the record until
    /// [`Record::stored`] says that it is done. `false`: the record wrote such a time before, and nothing is to do.
    ///
    /// `first_try_ms`: from when the record's alarm writes, if nothing has before: the time of a retry
    /// ([`STORE_RETRY_FIRST_MS`] from now), for the case that the call's own write does not end.
    pub fn to_store(&mut self, at_ms: u64, first_try_ms: u64) -> bool {
        if self.revoked_at_ms.is_none() || self.stored_ms.is_some_and(|stored| stored >= at_ms) {
            return false;
        }
        self.store.get_or_insert(Store {
            attempts: 0,
            next_try_ms: first_try_ms,
        });
        true
    }

    /// What a write to the session store writes now: the user's latest time of revocation, when a write is still to
    /// be done. With it, how often the write has failed (for [`Record::not_stored`]).
    pub fn storing(&self) -> Option<(u64, u32)> {
        Some((self.revoked_at_ms?, self.store.as_ref()?.attempts))
    }

    /// Whether the record wrote a time of revocation at or after `at_ms` to the session store.
    pub fn has_stored(&self, at_ms: u64) -> bool {
        self.stored_ms.is_some_and(|stored| stored >= at_ms)
    }

    /// The session store took the time `at_ms`. The write that is still to be done stays when a later revocation
    /// came while this one was written.
    pub fn stored(&mut self, at_ms: u64) {
        self.stored_ms = Some(self.stored_ms.map_or(at_ms, |stored| stored.max(at_ms)));
        if self
            .revoked_at_ms
            .is_none_or(|latest| self.stored_ms >= Some(latest))
        {
            self.store = None;
        }
    }

    /// A write to the session store failed. The record's alarm writes again after 2 seconds, then after twice as
    /// long each time, up to once an hour; `variation` (0 to 1) moves each interval by up to a tenth either way.
    /// `seen`: the count [`Record::storing`] gave when the write began, so that a failure counts once.
    ///
    /// `by_alarm`: the write was the alarm's own. Only those make the next one wait longer. After a write of a
    /// call's that failed, the alarm writes 2 seconds later: calls that KV refuses one after another for its rate
    /// would otherwise move the write of the latest time further away with each call.
    pub fn not_stored(&mut self, seen: u32, by_alarm: bool, now_ms: u64, variation: f64) {
        if let Some(store) = self.store.as_mut().filter(|store| store.attempts == seen) {
            if !by_alarm {
                store.attempts = 0;
            }
            let interval = STORE_RETRY_FIRST_MS
                .saturating_mul(1u64 << store.attempts.min(20))
                .min(RETRY_MAX_MS);
            store.attempts += 1;
            store.next_try_ms =
                now_ms + (interval as f64 * (0.9 + 0.2 * variation.clamp(0.0, 1.0))) as u64;
        }
    }

    /// Whether the record's alarm is to write the session store now.
    pub fn store_due(&self, now_ms: u64) -> bool {
        self.revoked_at_ms.is_some()
            && self
                .store
                .as_ref()
                .is_some_and(|store| store.next_try_ms <= now_ms)
    }

    /// A Gate of an older version writes the session store itself after this revocation, outside the record's
    /// order. From `at_ms` the record's alarm writes the user's latest time once more ([`Record::begin_repair`]),
    /// whatever the record has written by then; of several such revocations, the latest time counts.
    ///
    /// **One write, at one time.** A write of that Gate's which reaches the store after it is not put right: the
    /// store then holds that Gate's time until the user's next revocation is written.
    pub fn repair_from(&mut self, at_ms: u64) {
        if self.revoked_at_ms.is_some() {
            self.repair_ms = Some(self.repair_ms.map_or(at_ms, |repair| repair.max(at_ms)));
        }
    }

    /// The time of the write after an older Gate's has come: the user's latest time is to be written now, also when
    /// the record wrote that very time before ([`Record::storing`] gives it, and [`Record::store_due`] is true).
    /// `false`: no such write is due.
    pub fn begin_repair(&mut self, now_ms: u64) -> bool {
        if self.revoked_at_ms.is_none() || self.repair_ms.is_none_or(|repair| repair > now_ms) {
            return false;
        }
        self.repair_ms = None;
        match self.store.as_mut() {
            Some(store) => store.next_try_ms = store.next_try_ms.min(now_ms),
            None => {
                self.store = Some(Store {
                    attempts: 0,
                    next_try_ms: now_ms,
                })
            }
        }
        true
    }

    /// This version of the Worker has no class for the rooms. Cloudflare takes such a Worker only when the class is
    /// not there: deleted with its objects by a deploy (`WebSockets::DeleteData`), which ends their connections, or
    /// never created. So nothing the record kept of rooms is left to close, and it is dropped: the rooms of each
    /// session and the closings no room has confirmed. A closing answers `Complete` from here on.
    ///
    /// A binding to the rooms that is merely missing where the Worker has the class is not this case, and confirms
    /// nothing. Returns whether the record changed.
    pub fn rooms_deleted(&mut self) -> bool {
        let had = !self.open.is_empty()
            || self
                .sessions
                .values()
                .any(|session| !session.rooms.is_empty());
        self.open.clear();
        for session in self.sessions.values_mut() {
            session.rooms.clear();
            session.entered.clear();
        }
        had
    }

    /// A room has confirmed a closing: it closed the connections the notice covers, and it refuses one that is still
    /// being accepted.
    pub fn confirmed(&mut self, closing: u64) {
        self.open.retain(|o| o.notice.closing != closing);
    }

    /// How often a closing's notice has been tried without a confirmation. `None`: the closing is confirmed, or was
    /// never there.
    pub fn attempts(&self, closing: u64) -> Option<u32> {
        self.open
            .iter()
            .find(|o| o.notice.closing == closing)
            .map(|o| o.attempts)
    }

    /// A notice did not reach its room, or the room did not confirm. The record's alarm tries again after 5 seconds,
    /// then after twice as long each time, up to once an hour; `variation` (0 to 1) moves each interval by up to a
    /// tenth either way.
    ///
    /// `seen`: what [`Record::attempts`] answered when this try began. A try counts once: when two carry the same
    /// notice side by side (a call of the site's and the alarm) and both fail, the second finds the count moved
    /// and changes nothing, so the next interval is not doubled twice.
    pub fn not_confirmed(&mut self, closing: u64, seen: u32, now_ms: u64, variation: f64) {
        if let Some(open) = self
            .open
            .iter_mut()
            .find(|o| o.notice.closing == closing && o.attempts == seen)
        {
            let interval = RETRY_FIRST_MS
                .saturating_mul(1u64 << open.attempts.min(20))
                .min(RETRY_MAX_MS);
            open.attempts += 1;
            open.next_try_ms =
                now_ms + (interval as f64 * (0.9 + 0.2 * variation.clamp(0.0, 1.0))) as u64;
        }
    }

    /// The notices the record's alarm is to carry now. A closing whose time has come without a confirmation is not
    /// tried any more: its state is `ExpiredUnconfirmed`.
    pub fn due(&mut self, now_ms: u64) -> Vec<Notice> {
        let mut due = Vec::new();
        for open in self.open.iter_mut().filter(|o| o.by_alarm && !o.expired) {
            if now_ms >= open.until_ms {
                open.expired = true;
            } else if open.next_try_ms <= now_ms {
                due.push(open.notice.clone());
            }
        }
        due
    }

    /// When the record's alarm is to run next, if it has something to try: a notice, or a write to the session
    /// store.
    pub fn next_alarm_ms(&self) -> Option<u64> {
        let notices = self
            .open
            .iter()
            .filter(|o| o.by_alarm && !o.expired)
            .map(|o| o.next_try_ms.min(o.until_ms));
        notices
            .chain(self.store.as_ref().map(|store| store.next_try_ms))
            .chain(self.repair_ms)
            .min()
    }

    /// Drops what no later call needs. `marker_ms`: how long the session store keeps a marker of an ended session
    /// (the longest a session can last).
    ///
    /// - A registration, once its 30 seconds are over.
    /// - An operation ID, once it is past its 24 hours, with a closing that only the site tries again. A closing the
    ///   alarm tries goes on until its own time.
    /// - A session, once it can no longer be used, no registration of it is left, and nothing of its end is still
    ///   tried. A session whose closing was given up without a confirmation stays 24 hours longer, so that a retry
    ///   by the site is answered `ExpiredUnconfirmed` for as long as one under an operation ID is.
    /// - The latest time of revocation, once no session from before it can still be shown, with what the record
    ///   knows of the session store's marker (the store drops the marker at the same age).
    pub fn prune(&mut self, now_ms: u64, marker_ms: u64) {
        self.registrations.retain(|_, r| now_ms <= r.deadline_ms);
        self.operations
            .retain(|_, o| now_ms < o.time_ms.saturating_add(OPERATION_ID_MS));
        let (operations, sessions) = (&self.operations, &self.sessions);
        self.open.retain(|o| match &o.origin {
            Origin::Operation(id) => operations.contains_key(id) || (o.by_alarm && !o.expired),
            Origin::Session(id) => sessions.contains_key(id),
        });
        // Pending notices own their destinations. Keep the end itself until expiry
        // so a registration cannot revive it, including after reading an older record.
        for session in self.sessions.values_mut().filter(|s| s.ended) {
            session.rooms.clear();
            session.entered.clear();
        }
        let (registrations, open) = (&self.registrations, &self.open);
        self.sessions.retain(|id, s| {
            // A closing that was given up is still answered for as long as an operation ID is: 24 hours from then
            now_ms <= s.expires_ms
                || registrations.values().any(|r| &r.session == id)
                || open.iter().any(|o| {
                    o.origin == Origin::Session(id.clone())
                        && (!o.expired || now_ms < o.until_ms + OPERATION_ID_MS)
                })
        });
        self.open.retain(|o| match &o.origin {
            Origin::Session(id) => self.sessions.contains_key(id),
            Origin::Operation(_) => true,
        });
        if self.revoked_at_ms.is_some_and(|at| now_ms > at + marker_ms) {
            self.revoked_at_ms = None;
        }
        if self.revoked_at_ms.is_none() {
            (self.stored_ms, self.store, self.repair_ms) = (None, None, None);
        }
    }

    /// The time from which [`Record::prune`] leaves nothing, if no call comes before it.
    pub fn empty_at_ms(&self, marker_ms: u64) -> u64 {
        let registrations = self.registrations.values().map(|r| r.deadline_ms);
        let operations = self
            .operations
            .values()
            .map(|o| o.time_ms.saturating_add(OPERATION_ID_MS));
        let sessions = self.sessions.values().map(|s| s.expires_ms);
        let open = self.open.iter().map(|o| o.until_ms + OPERATION_ID_MS);
        let revoked = self.revoked_at_ms.iter().map(|at| at + marker_ms);
        registrations
            .chain(operations)
            .chain(sessions)
            .chain(open)
            .chain(revoked)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Whether the record holds nothing any more.
    pub fn is_empty(&self) -> bool {
        self.revoked_at_ms.is_none()
            && self.sessions.is_empty()
            && self.registrations.is_empty()
            && self.operations.is_empty()
            && self.open.is_empty()
    }
}

/// What a room keeps of a notice it has confirmed: the connections it does not accept. For a connection whose
/// registration was already used and whose socket was not open when the notice came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    /// The user, by the tag the record is named with
    pub user: String,
    pub sessions: Option<Vec<String>>,
    pub number: u64,
    pub until_ms: u64,
    pub reason: Reason,
}

impl Refusal {
    /// Whether a connection of this user, session and registration number is one the notice covers.
    pub fn covers(&self, user: &str, session: &str, number: u64) -> bool {
        self.user == user
            && number <= self.number
            && self
                .sessions
                .as_ref()
                .is_none_or(|sessions| sessions.iter().any(|s| s == session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;
    const T0: u64 = 1_800_000_000_000;
    /// The lifetime a record takes at its first use, in these tests
    const LIFE: u64 = 7;

    fn room(name: &str) -> RoomRef {
        RoomRef {
            route: "chat".to_string(),
            room: name.to_string(),
        }
    }

    /// An operation ID of a time, apart by `n`.
    fn op(time_ms: u64, n: u8) -> String {
        uuid_v7(time_ms, &[n; 10])
    }

    /// A session that is connected: registered and used in a room. Returns the number of the use: the last number
    /// the record gave, which a notice fixed now covers, as it covers the registration's.
    fn connected(record: &mut Record, now: u64, session: &str, name: &str) -> u64 {
        let registered = record
            .register(now, session, T0 - 1000, T0 + 24 * HOUR, "chat")
            .unwrap();
        record
            .use_registration(now, registered.number, &room(name), LIFE)
            .unwrap()
            .number
    }

    #[test]
    fn pruning_ended_rooms_preserves_denial_notices_and_operation_retries() {
        let mut record = Record::default();
        connected(&mut record, T0, "s", "a");
        connected(&mut record, T0, "other", "b");
        let end = record.end_session(T0, "s", T0 + HOUR);
        let old = serde_json::to_string(&record).unwrap();
        let mut record: Record = serde_json::from_str(&old).unwrap();
        record.prune(T0, HOUR);
        assert!(record.rooms_of("s").is_empty());
        assert!(record.sessions["s"].entered.is_empty());
        assert_eq!(record.rooms_of("other"), [room("b")]);
        assert_eq!(record.session_closing("s"), end);
        assert!(record.knows_session("s"));
        assert_eq!(
            record.register(T0, "s", T0, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );

        let id = op(T0, 1);
        let revoked = record.revoke(T0, &id, T0).unwrap();
        assert!(record.to_store(T0, T0 + STORE_RETRY_FIRST_MS));
        record.prune(T0, HOUR);
        assert!(record.rooms_of("other").is_empty());
        assert_eq!(record.revoke(T0 + 1, &id, T0 + 1).unwrap(), revoked);
        assert_eq!(record.storing(), Some((T0, 0)));
    }

    #[test]
    fn a_later_expiry_keeps_the_rooms_across_deployments() {
        let mut record = Record::default();
        for (i, hours) in [1, 3, 1].into_iter().enumerate() {
            let now = T0 + i as u64;
            let registration = record
                .register(now, "s", T0 - 1000, T0 + hours * HOUR, "chat")
                .unwrap();
            record
                .use_registration(now, registration.number, &room(&i.to_string()), LIFE)
                .unwrap();
        }
        record.prune(T0 + HOUR + 1, 400 * 24 * HOUR);
        let fixed = record.end_session(T0 + HOUR + 2, "s", T0 + 3 * HOUR);
        assert_eq!(fixed.state, Closing::Pending);
        assert!(fixed.notices.iter().any(|notice| notice.room == room("1")));
    }

    #[test]
    fn a_known_logout_can_extend_retention_without_retargeting_the_closing() {
        let mut record = Record::default();
        connected(&mut record, T0, "s", "a");
        let fixed = record.end_session(T0 + 1, "s", T0 + 72 * HOUR);
        assert_eq!(fixed.state, Closing::Pending);
        assert_eq!(record.sessions["s"].expires_ms, T0 + 72 * HOUR);
        // Neither a shorter known expiry nor the conservative fallback changes this deadline.
        assert_eq!(record.end_session(T0 + 2, "s", T0 + HOUR), fixed);
        assert_eq!(
            record
                .end_unseen_session(T0 + 3, "s", T0 + 400 * 24 * HOUR, false)
                .unwrap(),
            fixed
        );
        assert_eq!(record.sessions["s"].expires_ms, T0 + 72 * HOUR);
        record.confirmed(fixed.notices[0].closing);
        record.prune(T0 + 25 * HOUR, 400 * 24 * HOUR);
        assert_eq!(
            record.register(T0 + 25 * HOUR, "s", T0 - 1000, T0 + 72 * HOUR, "chat"),
            Err(Refused::SessionEnded)
        );

        // A repeated end with a later known expiry keeps the end without reopening a notice.
        let later = record.end_session(T0 + 26 * HOUR, "s", T0 + 96 * HOUR);
        assert_eq!(
            later,
            Fixed {
                state: Closing::Complete,
                notices: vec![]
            }
        );
        record.prune(T0 + 73 * HOUR, 400 * 24 * HOUR);
        assert!(record.sessions["s"].ended);
        record.prune(T0 + 96 * HOUR + 1, 400 * 24 * HOUR);
        assert!(!record.sessions.contains_key("s"));
    }

    #[test]
    fn operation_ids() {
        let id = uuid_v7(T0, &[0xff; 10]);
        assert_eq!(id.len(), 36);
        assert_eq!(uuid_v7_time_ms(&id), Some(T0));
        assert_eq!(&id[14..15], "7");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
        assert_eq!(
            uuid_v7_time_ms("018f2b6e-7c1a-7000-8000-000000000000"),
            Some(0x018f_2b6e_7c1a)
        );
        assert_eq!(
            uuid_v7_time_ms("018F2B6E-7C1A-7000-B000-000000000000"),
            Some(0x018f_2b6e_7c1a)
        );
        // Another version, another variant, another form
        for bad in [
            "018f2b6e-7c1a-4000-8000-000000000000",
            "018f2b6e-7c1a-7000-c000-000000000000",
            "018f2b6e7c1a70008000000000000000",
            "018f2b6e-7c1a-7000-8000-00000000000g",
            "",
            "018f2b6e-7c1a-7000-8000-0000000000000",
        ] {
            assert_eq!(uuid_v7_time_ms(bad), None, "{bad}");
        }
        // Good for 24 hours from the time in it, which may be up to 60 seconds ahead
        assert_eq!(operation_time(&id, T0), Ok(T0));
        assert_eq!(operation_time(&id, T0 - OPERATION_ID_AHEAD_MS), Ok(T0));
        assert_eq!(
            operation_time(&id, T0 - OPERATION_ID_AHEAD_MS - 1),
            Err(OperationRefused::Ahead)
        );
        assert_eq!(operation_time(&id, T0 + OPERATION_ID_MS - 1), Ok(T0));
        assert_eq!(
            operation_time(&id, T0 + OPERATION_ID_MS),
            Err(OperationRefused::Expired)
        );
        assert_eq!(
            operation_time("not an id", T0),
            Err(OperationRefused::NotAnId)
        );
        // On a Worker without the record the time in the ID is not ahead at all. A call there writes the time it
        // is made at, and a call again leaves a marker from the ID's time on: the first call at T0 + 10 writes
        // T0 + 10, and the call again at T0 + 3000 finds it at or after the ID's time
        assert_eq!(operation_time_without_record(&id, T0), Ok(T0));
        let from = operation_time_without_record(&id, T0 + 3000).unwrap();
        assert!(T0 + 10 >= from);
        // With an ID 30 seconds ahead, the marker of a first call at T0 would be before the ID's time, and the call
        // again would write a new time over it, ending a session started between the two. So it is refused, at
        // the first call and at any other until its time has come
        let ahead = op(T0 + 30_000, 2);
        assert_eq!(operation_time(&ahead, T0), Ok(T0 + 30_000));
        assert_eq!(
            operation_time_without_record(&ahead, T0),
            Err(OperationRefused::Ahead)
        );
        assert_eq!(
            operation_time_without_record(&ahead, T0 + 3000),
            Err(OperationRefused::Ahead)
        );
        assert_eq!(
            operation_time_without_record(&id, T0 - 1),
            Err(OperationRefused::Ahead)
        );
        assert_eq!(
            operation_time_without_record(&ahead, T0 + 30_000),
            Ok(T0 + 30_000)
        );
        assert_eq!(
            operation_time_without_record(&id, T0 + OPERATION_ID_MS),
            Err(OperationRefused::Expired)
        );
        assert_eq!(
            operation_time_without_record("not an id", T0),
            Err(OperationRefused::NotAnId)
        );
    }

    /// A registration is good once, for 30 seconds, on its route.
    #[test]
    fn a_registration_is_good_once_and_for_30_seconds() {
        let mut record = Record::default();
        let first = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        assert_eq!(
            first,
            Registered {
                number: 1,
                deadline_ms: T0 + REGISTRATION_MS
            }
        );
        // The use is given the next number of the same count
        assert_eq!(
            record.use_registration(T0 + 10, 1, &room("a"), LIFE),
            Ok(Entered {
                number: 2,
                lifetime: LIFE
            })
        );
        // A second connection with the same registration
        assert_eq!(
            record.use_registration(T0 + 20, 1, &room("a"), LIFE),
            Err(Refused::Used)
        );
        // After the time
        let second = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        assert_eq!(second.number, 3);
        // The record keeps the lifetime it took at the first use
        assert_eq!(
            record.use_registration(T0 + REGISTRATION_MS, 3, &room("a"), LIFE + 1),
            Ok(Entered {
                number: 4,
                lifetime: LIFE
            })
        );
        let third = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        assert_eq!(
            record.use_registration(T0 + REGISTRATION_MS + 1, third.number, &room("a"), LIFE),
            Err(Refused::Late)
        );
        // Another route's room, and a number that was never given
        let fourth = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        assert_eq!(
            record.use_registration(
                T0,
                fourth.number,
                &RoomRef {
                    route: "other".into(),
                    room: "a".into()
                },
                LIFE
            ),
            Err(Refused::Unknown)
        );
        assert_eq!(
            record.use_registration(T0, 99, &room("a"), LIFE),
            Err(Refused::Unknown)
        );
        // A session past its time is given none
        assert_eq!(
            record.register(T0 + HOUR, "s1", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionExpired)
        );
    }

    /// A handshake and the end of its session that overlap: each order at the record.
    #[test]
    fn a_handshake_and_the_end_of_its_session() {
        // The end returns before the Gate registers: the registration is refused
        let mut record = Record::default();
        assert_eq!(
            record.end_session(T0, "s1", T0 + HOUR),
            Fixed {
                notices: vec![],
                state: Closing::Complete
            }
        );
        assert_eq!(
            record.register(T0 + 1, "s1", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );

        // The end returns after the registration and before the room asks: the question is refused, whether or not
        // a notice reaches the room (there is none to send: no room is known yet)
        let mut record = Record::default();
        let registered = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        assert_eq!(
            record.end_session(T0 + 1, "s1", T0 + HOUR),
            Fixed {
                notices: vec![],
                state: Closing::Complete
            }
        );
        assert_eq!(
            record.use_registration(T0 + 2, registered.number, &room("a"), LIFE),
            Err(Refused::SessionEnded)
        );

        // The room asked first: its room is told, and refuses the connection until the registration's time is over
        let mut record = Record::default();
        let number = connected(&mut record, T0, "s1", "a");
        let fixed = record.end_session(T0 + 5, "s1", T0 + HOUR);
        assert_eq!(fixed.state, Closing::Pending);
        assert_eq!(
            fixed.notices,
            [Notice {
                closing: 1,
                room: room("a"),
                sessions: Some(vec!["s1".into()]),
                number,
                refuse_until_ms: T0 + REGISTRATION_MS,
                reason: Reason::SessionEnded
            }]
        );
        let refusal = Refusal {
            user: "u".into(),
            sessions: fixed.notices[0].sessions.clone(),
            number: fixed.notices[0].number,
            until_ms: fixed.notices[0].refuse_until_ms,
            reason: Reason::SessionEnded,
        };
        assert!(refusal.covers("u", "s1", number));
        assert!(
            !refusal.covers("u", "s2", number)
                && !refusal.covers("other", "s1", number)
                && !refusal.covers("u", "s1", number + 1)
        );
        // No new permission meanwhile, and after the confirmation
        assert_eq!(
            record.register(T0 + 6, "s1", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        record.confirmed(1);
        assert_eq!(
            record.session_closing("s1"),
            Fixed {
                notices: vec![],
                state: Closing::Complete
            }
        );
        assert_eq!(
            record.register(T0 + 7, "s1", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
    }

    /// The end of a session reaches every room in which it has a connection, once, and the state is `Pending` until
    /// each has confirmed: a room's confirmation is of the whole notice, not of one socket.
    #[test]
    fn overlapping_ends_share_confirmation_but_do_not_resend_each_others_notices() {
        for revoke_first in [false, true] {
            let mut record = Record::default();
            connected(&mut record, T0, "s", "a");
            let id = op(T0, 1);
            let (first, second) = if revoke_first {
                (
                    record.revoke(T0, &id, T0).unwrap().fixed,
                    record.end_session(T0, "s", 0),
                )
            } else {
                (
                    record.end_session(T0, "s", 0),
                    record.revoke(T0, &id, T0).unwrap().fixed,
                )
            };
            assert_eq!(second.state, Closing::Pending);
            assert!(second.notices.is_empty());
            assert_eq!(record.session_closing("unrelated").state, Closing::Complete);
            let mut expired = record.clone();
            expired.due(T0 + 24 * HOUR);
            assert_eq!(expired.operation_closing(&id), Closing::ExpiredUnconfirmed);
            assert_eq!(
                expired.session_closing("s").state,
                Closing::ExpiredUnconfirmed
            );
            record.confirmed(first.notices[0].closing);
            assert_eq!(record.session_closing("s").state, Closing::Complete);
            assert_eq!(record.operation_closing(&id), Closing::Complete);
        }
    }

    #[test]
    fn automatic_revocation_keeps_its_cutoff_through_delivery_and_retries() {
        let mut record = Record::default();
        connected(&mut record, T0, "earlier", "a");
        connected(&mut record, T0, "own", "b");
        let earlier = record.end_session(T0, "earlier", 0);
        let id = op(T0, 1);
        let first = record.revoke_automatic(T0, &id, T0).unwrap();
        assert_eq!(first.fixed.notices.len(), 1);
        record.prune(T0, 400 * 24 * HOUR);
        assert!(record.operations.is_empty());
        let mut record: Record =
            serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
        let retry = record.revoke_automatic(T0 + 1, &id, T0).unwrap();
        assert_eq!(retry, first);
        assert_eq!(record.open.len(), 2);
        record.confirmed(first.fixed.notices[0].closing);
        assert_eq!(
            record.revocation_closing(&id, first.at_ms),
            Closing::Pending
        );
        let retry = record.revoke_automatic(T0 + 2, &id, T0).unwrap();
        assert!(retry.fixed.notices.is_empty());
        assert_eq!(retry.fixed.state, Closing::Pending);
        let mut expired = record.clone();
        expired.due(T0 + 24 * HOUR);
        assert_eq!(
            expired.revocation_closing(&id, first.at_ms),
            Closing::ExpiredUnconfirmed
        );
        record.confirmed(earlier.notices[0].closing);
        assert_eq!(
            record.revocation_closing(&id, first.at_ms),
            Closing::Complete
        );
        assert!(record.operations.is_empty());
    }

    #[test]
    fn ordinary_revocation_keeps_no_history_and_works_at_the_operation_limit() {
        let mut record = Record::default();
        for n in 0..=255 {
            let id = op(T0, n);
            assert!(record.accepts_operation(&id, T0));
            record.revoke(T0, &id, T0).unwrap();
        }
        let next = op(T0 + 1, 0);
        assert!(!record.accepts_operation(&next, T0 + 1));
        assert!(record.accepts_operation(&op(T0, 1), T0 + 1));
        record.revoke_automatic(T0 + 1, &next, T0 + 1).unwrap();
        assert_eq!(record.revoked_at_ms, Some(T0 + 1));
        assert_eq!(record.operations.len(), 256);
        assert!(record.accepts_operation(&next, T0 + OPERATION_ID_MS));
    }

    #[test]
    fn records_keep_the_alarm_tag_across_storage_round_trips() {
        let mut record = Record::default();
        let old = serde_json::to_string(&record).unwrap();
        assert!(!old.contains("owner_tag"));
        record.owner_tag = Some("user-tag".into());
        let saved = serde_json::to_string(&record).unwrap();
        assert_eq!(
            serde_json::from_str::<Record>(&saved).unwrap().owner_tag,
            record.owner_tag
        );
        assert!(record.is_empty());
    }

    #[test]
    fn the_end_of_a_session_with_connections_in_two_rooms() {
        let mut record = Record::default();
        connected(&mut record, T0, "s1", "a");
        connected(&mut record, T0, "s1", "a");
        connected(&mut record, T0, "s1", "b");
        connected(&mut record, T0, "s2", "a");
        let fixed = record.end_session(T0 + 1, "s1", 0);
        assert_eq!(
            fixed
                .notices
                .iter()
                .map(|n| (n.room.room.as_str(), n.sessions.clone().unwrap()))
                .collect::<Vec<_>>(),
            [("a", vec!["s1".to_string()]), ("b", vec!["s1".to_string()])]
        );
        // The same end again fixes nothing new
        assert_eq!(record.end_session(T0 + 2, "s1", 0), fixed);
        record.confirmed(fixed.notices[0].closing);
        assert_eq!(record.session_closing("s1").state, Closing::Pending);
        record.confirmed(fixed.notices[1].closing);
        assert_eq!(record.session_closing("s1").state, Closing::Complete);
        // The other session is still good
        assert!(record
            .register(T0 + 3, "s2", T0 - 1000, T0 + HOUR, "chat")
            .is_ok());
    }

    /// A user is taken out of one room: what the operation covers, and what a retry under the same ID covers.
    #[test]
    fn a_user_taken_out_of_a_room() {
        let mut record = Record::default();
        let in_a = connected(&mut record, T0, "s1", "a");
        connected(&mut record, T0, "s1", "b");
        // A registration made before the operation and not used yet
        let waiting = record
            .register(T0, "s2", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        let id = op(T0, 1);
        let fixed = record.disconnect(T0 + 10, &id, &room("a")).unwrap();
        assert_eq!(fixed.state, Closing::Pending);
        assert_eq!(
            fixed.notices,
            [Notice {
                closing: 1,
                room: room("a"),
                sessions: None,
                number: waiting.number,
                refuse_until_ms: T0 + REGISTRATION_MS,
                reason: Reason::Removed
            }]
        );
        assert!(in_a <= fixed.notices[0].number);
        // The registration from before is void: the room's question is refused, and no connection opens
        assert_eq!(
            record.use_registration(T0 + 11, waiting.number, &room("a"), LIFE),
            Err(Refused::Void)
        );
        // The session is still valid: the site lets the member in again, and the member connects again
        let again = connected(&mut record, T0 + 20, "s1", "a");
        assert!(again > fixed.notices[0].number);
        // The room could not confirm, and the site tries again under the same ID: the number that was fixed, so
        // the connection made since is not covered
        let retried = record.disconnect(T0 + 30, &id, &room("a")).unwrap();
        assert_eq!(retried, fixed);
        let refusal = Refusal {
            user: "u".into(),
            sessions: None,
            number: retried.notices[0].number,
            until_ms: retried.notices[0].refuse_until_ms,
            reason: Reason::Removed,
        };
        assert!(refusal.covers("u", "s1", in_a) && !refusal.covers("u", "s1", again));
        record.confirmed(1);
        assert_eq!(
            record.disconnect(T0 + 40, &id, &room("a")).unwrap(),
            Fixed {
                notices: vec![],
                state: Closing::Complete
            }
        );

        // The same ID with another room, and as a revocation: in conflict, and nothing is fixed or closed
        let before = record.clone();
        assert_eq!(
            record.disconnect(T0 + 50, &id, &room("b")),
            Err(OperationRefused::Conflict)
        );
        assert_eq!(
            record.revoke(T0 + 50, &id, T0 + 50).unwrap_err(),
            OperationRefused::Conflict
        );
        assert_eq!(record, before);
        // An ID dated more than 60 seconds ahead, and one that is no UUIDv7
        assert_eq!(
            record.disconnect(T0, &op(T0 + OPERATION_ID_AHEAD_MS + 1, 2), &room("a")),
            Err(OperationRefused::Ahead)
        );
        assert_eq!(
            record.disconnect(T0, "an-id-of-my-own", &room("a")),
            Err(OperationRefused::NotAnId)
        );
        assert_eq!(record, before);
    }

    /// An operation ID past its 24 hours is answered with an error and closes nothing: without it a retry that came
    /// after the record dropped the ID would be a new closing, of the connections made since.
    #[test]
    fn an_operation_id_past_its_time() {
        let mut record = Record::default();
        connected(&mut record, T0, "s1", "a");
        let id = op(T0, 1);
        record.disconnect(T0, &id, &room("a")).unwrap();
        let later = T0 + OPERATION_ID_MS;
        record.prune(later, 400 * 24 * HOUR);
        let since = record
            .register(later, "s9", later - 1000, later + HOUR, "chat")
            .unwrap();
        record
            .use_registration(later, since.number, &room("a"), LIFE)
            .unwrap();
        let before = record.clone();
        assert_eq!(
            record.disconnect(later, &id, &room("a")),
            Err(OperationRefused::Expired)
        );
        assert_eq!(record, before);

        // An ID dated ahead, within the 60 seconds: 24 hours after the first call was received it is still the
        // operation of the first call, with the number fixed then
        let mut record = Record::default();
        connected(&mut record, T0, "s1", "a");
        let ahead = op(T0 + 30_000, 2);
        let first = record.disconnect(T0, &ahead, &room("a")).unwrap();
        let later = T0 + OPERATION_ID_MS;
        record.prune(later, 400 * 24 * HOUR);
        let since = record
            .register(later, "s9", later - 1000, later + HOUR, "chat")
            .unwrap();
        let retried = record.disconnect(later, &ahead, &room("a")).unwrap();
        assert_eq!(retried, first);
        assert!(since.number > retried.notices[0].number);
        assert!(record
            .use_registration(later, since.number, &room("a"), LIFE)
            .is_ok());
        // And once its own time has come, it has expired
        assert_eq!(
            record.disconnect(T0 + 30_000 + OPERATION_ID_MS, &ahead, &room("a")),
            Err(OperationRefused::Expired)
        );
    }

    /// `revoke_user` under an operation ID: the time of the revocation and the number stay as the first call fixed
    /// them, so a session made by logging in again is not ended by a retry.
    #[test]
    fn a_revocation_and_its_retry() {
        let mut record = Record::default();
        let old = connected(&mut record, T0, "s1", "a");
        let id = op(T0, 1);
        let first = record.revoke(T0 + 100, &id, T0 + 100).unwrap();
        assert_eq!(
            (first.at_ms, first.latest_ms, first.fixed.state),
            (T0 + 100, T0 + 100, Closing::Pending)
        );
        assert_eq!(
            first.fixed.notices,
            [Notice {
                closing: 1,
                room: room("a"),
                sessions: Some(vec!["s1".into()]),
                number: old,
                refuse_until_ms: T0 + REGISTRATION_MS,
                reason: Reason::SessionEnded
            }]
        );
        // The sessions from before the time get no permission, seen by the record before or not
        assert_eq!(
            record.register(T0 + 101, "s1", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        assert_eq!(
            record.register(T0 + 101, "unseen", T0 + 100, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        // The member logs in again and connects again
        let new = record
            .register(T0 + 200, "s2", T0 + 150, T0 + HOUR, "chat")
            .unwrap();
        record
            .use_registration(T0 + 200, new.number, &room("a"), LIFE)
            .unwrap();
        // The retry: the same time, the same notice; the new session is not among what it covers
        let retried = record.revoke(T0 + 300, &id, T0 + 300).unwrap();
        assert_eq!((retried.at_ms, retried.latest_ms), (T0 + 100, T0 + 100));
        assert_eq!(retried.fixed, first.fixed);
        assert!(record
            .register(T0 + 301, "s2", T0 + 150, T0 + HOUR, "chat")
            .is_ok());
        record.confirmed(1);
        assert_eq!(
            record.revoke(T0 + 400, &id, T0 + 400).unwrap().fixed,
            Fixed {
                notices: vec![],
                state: Closing::Complete
            }
        );
    }

    /// A retry under an older operation ID after a later revocation does not undo the later one.
    #[test]
    fn a_retry_under_an_older_id_after_a_later_revocation() {
        let mut record = Record::default();
        let (one, two) = (op(T0, 1), op(T0, 2));
        assert_eq!(
            record.revoke(T0 + 100, &one, T0 + 100).unwrap().latest_ms,
            T0 + 100
        );
        // A session made between the two
        let between = record
            .register(T0 + 150, "between", T0 + 150, T0 + HOUR, "chat")
            .unwrap();
        record
            .use_registration(T0 + 150, between.number, &room("a"), LIFE)
            .unwrap();
        let second = record.revoke(T0 + 200, &two, T0 + 200).unwrap();
        assert_eq!((second.at_ms, second.latest_ms), (T0 + 200, T0 + 200));
        assert_eq!(second.fixed.notices.len(), 1);
        // Again under the first ID: its own time, and the latest time is still the later one
        let again = record.revoke(T0 + 300, &one, T0 + 300).unwrap();
        assert_eq!((again.at_ms, again.latest_ms), (T0 + 100, T0 + 200));
        assert_eq!(
            record.register(T0 + 301, "between", T0 + 150, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        // A revocation whose time is earlier than the latest one (clocks apart) does not move it back either
        assert_eq!(
            record
                .revoke(T0 + 400, &op(T0, 3), T0 + 50)
                .unwrap()
                .latest_ms,
            T0 + 200
        );
    }

    /// The record writes the user's latest time of revocation to the session store: what is still to be written,
    /// what a write writes, and when the alarm writes again.
    #[test]
    fn the_time_of_revocation_in_the_session_store() {
        let marker_ms = 400 * 24 * HOUR;
        let mut record = Record::default();
        // Nothing to write before a revocation
        assert!(
            !record.to_store(T0, T0)
                && record.storing().is_none()
                && !record.store_due(T0 + HOUR)
                && record.next_alarm_ms().is_none()
        );
        let (one, two) = (op(T0, 1), op(T0, 2));
        let first = record.revoke(T0 + 100, &one, T0 + 100).unwrap();
        assert!(record.to_store(first.at_ms, T0 + 100 + STORE_RETRY_FIRST_MS));
        assert_eq!(record.storing(), Some((T0 + 100, 0)));
        assert!(!record.has_stored(T0 + 100));
        // The alarm is set for the case that the call's own write does not end
        assert_eq!(
            record.next_alarm_ms(),
            Some(T0 + 100 + STORE_RETRY_FIRST_MS)
        );
        assert!(!record.store_due(T0 + 100) && record.store_due(T0 + 100 + STORE_RETRY_FIRST_MS));
        // A later revocation comes while the first is written: the write of the first leaves the later one to do
        let second = record.revoke(T0 + 200, &two, T0 + 200).unwrap();
        assert!(record.to_store(second.at_ms, T0 + 200 + STORE_RETRY_FIRST_MS));
        record.stored(T0 + 100);
        assert!(record.has_stored(T0 + 100) && !record.has_stored(T0 + 200));
        assert_eq!(record.storing(), Some((T0 + 200, 0)));
        // A retry under the first ID has nothing to write: the store holds a time at or after its own
        let retried = record.revoke(T0 + 250, &one, T0 + 250).unwrap();
        assert!(!record.to_store(retried.at_ms, T0 + 250));
        // The write fails: 2 seconds, then twice as long each time, up to once an hour; a failure counts once
        record.not_stored(0, false, T0 + 300, 0.5);
        assert_eq!(
            (record.storing(), record.next_alarm_ms()),
            (Some((T0 + 200, 1)), Some(T0 + 300 + STORE_RETRY_FIRST_MS))
        );
        record.not_stored(0, true, T0 + 300, 0.5);
        assert_eq!(record.storing(), Some((T0 + 200, 1)));
        record.not_stored(1, true, T0 + 400, 0.5);
        assert_eq!(
            record.next_alarm_ms(),
            Some(T0 + 400 + 2 * STORE_RETRY_FIRST_MS)
        );
        record.not_stored(2, true, T0 + 400, 0.0);
        assert_eq!(
            record.next_alarm_ms(),
            Some(T0 + 400 + (4.0 * STORE_RETRY_FIRST_MS as f64 * 0.9) as u64)
        );
        // A call's own write that fails does not make the alarm wait longer, however many fail one after another
        for _ in 0..12 {
            let seen = record.storing().unwrap().1;
            record.not_stored(seen, false, T0 + 500, 0.5);
        }
        assert_eq!(
            (record.storing(), record.next_alarm_ms()),
            (Some((T0 + 200, 1)), Some(T0 + 500 + STORE_RETRY_FIRST_MS))
        );
        for seen in 1..40 {
            record.not_stored(seen, true, T0 + 400, 0.5);
        }
        assert_eq!(record.next_alarm_ms(), Some(T0 + 400 + RETRY_MAX_MS));
        // The write that is still to be done keeps the record, and survives a save
        record.prune(T0 + 25 * HOUR, marker_ms);
        assert_eq!(record.storing(), Some((T0 + 200, 40)));
        let kept: Record = serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
        assert_eq!(kept, record);
        // The store takes the latest time: nothing is left to write, and nothing sets the alarm for it
        record.stored(T0 + 200);
        assert!(
            record.has_stored(T0 + 200)
                && record.storing().is_none()
                && !record.store_due(T0 + 400 * HOUR)
                && record.next_alarm_ms().is_none()
        );
        // A revocation whose time is earlier than the latest one (clocks apart) has nothing to write either
        let earlier = record
            .revoke(T0 + 26 * HOUR, &op(T0 + 26 * HOUR, 3), T0 + 50)
            .unwrap();
        assert!(!record.to_store(earlier.at_ms, T0 + 26 * HOUR));
        // What the record knows of the store goes with the time of revocation, when the store drops its marker
        record.prune(T0 + 200 + marker_ms + 1, marker_ms);
        assert!(record.is_empty() && !record.has_stored(0));
        assert_eq!(
            serde_json::to_string(&record).unwrap(),
            serde_json::to_string(&Record::default()).unwrap()
        );

        // A record of before this version says nothing of the store: it reads as "none written", and no write is
        // begun for a revocation of that time. A retry of the operation writes: what its Gate wrote is not known
        let mut before: Record = serde_json::from_str(r#"{"last":0,"revoked_at_ms":1800000000100,"sessions":{},"registrations":{},"operations":{},"open":[],"last_closing":0}"#).unwrap();
        assert!(
            before.storing().is_none()
                && before.next_alarm_ms().is_none()
                && !before.store_due(T0 + HOUR)
        );
        assert!(before.to_store(T0 + 100, T0 + 200));
        assert_eq!(before.storing(), Some((T0 + 100, 0)));
        // A Gate that writes the store itself: the record writes once more later, and not at once
        let mut beside = Record::default();
        beside.repair_from(T0 + 1);
        assert!(
            beside.next_alarm_ms().is_none(),
            "nothing is revoked, so there is nothing to write once more"
        );
        beside.revoke(T0, &one, T0).unwrap();
        beside.repair_from(T0 + STORE_AFTER_GATE_MS);
        assert!(beside.storing().is_none() && !beside.store_due(T0 + HOUR));
        assert_eq!(beside.next_alarm_ms(), Some(T0 + STORE_AFTER_GATE_MS));
        assert!(!beside.begin_repair(T0 + STORE_AFTER_GATE_MS - 1));
        // A revocation from a Gate of this version comes before that time, and the store takes the record's write
        // of it. That does not end the write to come: the older Gate's write can still arrive after this one
        let later = beside.revoke(T0 + 1000, &two, T0 + 1000).unwrap();
        assert!(beside.to_store(later.at_ms, T0 + 1000 + STORE_RETRY_FIRST_MS));
        beside.stored(T0 + 1000);
        assert!(beside.storing().is_none() && beside.has_stored(T0 + 1000));
        assert_eq!(beside.next_alarm_ms(), Some(T0 + STORE_AFTER_GATE_MS));
        let kept: Record = serde_json::from_str(&serde_json::to_string(&beside).unwrap()).unwrap();
        assert_eq!(kept, beside);
        // At its time the alarm writes the latest time, though the record wrote that time before; and once
        assert!(
            beside.begin_repair(T0 + STORE_AFTER_GATE_MS)
                && beside.store_due(T0 + STORE_AFTER_GATE_MS)
        );
        assert_eq!(beside.storing(), Some((T0 + 1000, 0)));
        assert!(!beside.begin_repair(T0 + HOUR));
        beside.stored(T0 + 1000);
        assert!(beside.storing().is_none() && beside.next_alarm_ms().is_none());
        // Of several revocations from such Gates the latest time counts, and a write that fails is tried again as
        // any write of the record's
        beside.repair_from(T0 + 7000);
        beside.repair_from(T0 + 6000);
        assert_eq!(beside.next_alarm_ms(), Some(T0 + 7000));
        assert!(beside.begin_repair(T0 + 7000));
        beside.not_stored(0, true, T0 + 7000, 0.5);
        assert_eq!(
            beside.next_alarm_ms(),
            Some(T0 + 7000 + STORE_RETRY_FIRST_MS)
        );
        // While a write waits for its next try, the time of such a write comes: it is written then
        beside.repair_from(T0 + 7500);
        assert!(
            !beside.store_due(T0 + 7500)
                && beside.begin_repair(T0 + 7500)
                && beside.store_due(T0 + 7500)
        );
        // It goes with the time of revocation
        beside.repair_from(T0 + 9000);
        beside.prune(T0 + 1000 + 400 * 24 * HOUR + 1, 400 * 24 * HOUR);
        assert!(beside.next_alarm_ms().is_none() && beside.is_empty());
    }

    /// A Worker that keeps the record and no longer has the rooms' class (`WebSockets::DeleteData` with
    /// `RevocationRecord::Enabled`): what the record kept of rooms is dropped, with a closing no room had confirmed.
    #[test]
    fn the_rooms_are_deleted_and_the_record_stays() {
        let mut record = Record::default();
        connected(&mut record, T0, "s1", "a");
        connected(&mut record, T0, "s2", "b");
        connected(&mut record, T0, "s3", "a");
        // A logout whose room has not confirmed, and a revocation under an ID whose rooms have not either
        assert_eq!(
            record.end_session(T0 + 100, "s1", T0 + 24 * HOUR).state,
            Closing::Pending
        );
        let id = op(T0, 1);
        let revoked = record.revoke(T0 + 200, &id, T0 + 200).unwrap();
        assert_eq!(
            (revoked.fixed.state, revoked.fixed.notices.len()),
            (Closing::Pending, 2)
        );
        assert!(!record.due(T0 + 200 + RETRY_FIRST_MS).is_empty());
        // The member's session made since, in a room too
        let new = record
            .register(T0 + 300, "s4", T0 + 250, T0 + 24 * HOUR, "chat")
            .unwrap();
        record
            .use_registration(T0 + 300, new.number, &room("a"), LIFE)
            .unwrap();

        assert!(record.rooms_deleted());
        // Nothing is left to carry, and both closings answer Complete
        assert!(record.due(T0 + HOUR).is_empty() && record.next_alarm_ms().is_none());
        assert_eq!(
            record.session_closing("s1"),
            Fixed {
                notices: vec![],
                state: Closing::Complete
            }
        );
        assert_eq!(record.operation_closing(&id), Closing::Complete);
        let retried = record.revoke(T0 + 400, &id, T0 + 400).unwrap();
        assert_eq!(
            (retried.at_ms, retried.fixed),
            (
                T0 + 200,
                Fixed {
                    notices: vec![],
                    state: Closing::Complete
                }
            )
        );
        // A revocation after it has no room to tell, for a session that had connected either
        let next = record.revoke(T0 + 500, &op(T0, 2), T0 + 500).unwrap();
        assert_eq!(
            (next.latest_ms, next.fixed),
            (
                T0 + 500,
                Fixed {
                    notices: vec![],
                    state: Closing::Complete
                }
            )
        );
        // What is not of rooms stays: the ends, the time of revocation, the operation
        assert_eq!(
            record.register(T0 + 600, "s1", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        assert!(!record.rooms_deleted(), "nothing more to drop");
        // A record that never knew a room
        let mut plain = Record::default();
        plain.revoke(T0, &id, T0).unwrap();
        assert!(!plain.rooms_deleted());
    }

    /// The record's alarm tries a notice again until the time fixed with the operation, and then stops.
    #[test]
    fn the_alarm_tries_again_until_the_time() {
        let mut record = Record::default();
        let registered = record
            .register(T0, "s1", T0 - 1000, T0 + 3 * HOUR, "chat")
            .unwrap();
        record
            .use_registration(T0, registered.number, &room("a"), LIFE)
            .unwrap();
        let fixed = record.end_session(T0, "s1", 0);
        let closing = fixed.notices[0].closing;
        // The first try is the call's own, at once, and not the alarm's: the alarm is set for 5 seconds later, for a
        // call that ended before it carried the notice
        assert_eq!(record.next_alarm_ms(), Some(T0 + RETRY_FIRST_MS));
        assert_eq!(record.due(T0), []);
        // Then 5 seconds after a failed try, then twice as long each time, up to an hour
        let mut now = T0;
        let mut waits = Vec::new();
        for tried in 0..12 {
            assert_eq!(record.due(now).len(), usize::from(tried > 0));
            assert_eq!(record.attempts(closing), Some(tried));
            record.not_confirmed(closing, tried, now, 0.5);
            // The same try failing a second time (two carried the notice side by side) is counted once
            record.not_confirmed(closing, tried, now + 1, 0.5);
            assert_eq!(record.attempts(closing), Some(tried + 1));
            let next = record.next_alarm_ms().unwrap();
            waits.push(next - now);
            if next >= T0 + 3 * HOUR {
                break;
            }
            assert_eq!(record.due(next - 1), [], "nothing is due before its time");
            now = next;
        }
        assert_eq!(
            waits[..11],
            [
                5_000,
                10_000,
                20_000,
                40_000,
                80_000,
                160_000,
                320_000,
                640_000,
                1_280_000,
                2_560_000,
                RETRY_MAX_MS
            ]
        );
        // The variation: a tenth either way
        let mut varied = record.clone();
        varied.not_confirmed(closing, varied.attempts(closing).unwrap(), now, 0.0);
        assert_eq!(
            varied.next_alarm_ms().unwrap().min(T0 + 3 * HOUR),
            (now + RETRY_MAX_MS * 9 / 10).min(T0 + 3 * HOUR)
        );
        // The session's expiry comes without the room's confirmation: nothing is tried any more
        assert_eq!(record.session_closing("s1").state, Closing::Pending);
        assert_eq!(record.due(T0 + 3 * HOUR), []);
        assert_eq!(
            record.session_closing("s1"),
            Fixed {
                notices: vec![],
                state: Closing::ExpiredUnconfirmed
            }
        );
        assert_eq!(record.next_alarm_ms(), None);
        // Expiry is not a confirmation: the state does not become Complete because the time has passed
        assert_eq!(
            record.end_session(T0 + 3 * HOUR + 1, "s1", 0).state,
            Closing::ExpiredUnconfirmed
        );
    }

    /// A closing the site tries again (`disconnect_member`) is not the alarm's.
    #[test]
    fn the_alarm_leaves_a_rooms_closing_to_the_site() {
        let mut record = Record::default();
        connected(&mut record, T0, "s1", "a");
        let fixed = record.disconnect(T0, &op(T0, 1), &room("a")).unwrap();
        assert_eq!(fixed.state, Closing::Pending);
        assert_eq!(record.next_alarm_ms(), None);
        assert_eq!(record.due(T0 + HOUR), []);
    }

    /// What the record drops, and when.
    #[test]
    fn what_the_record_keeps() {
        const MARKER: u64 = 400 * 24 * HOUR;
        let mut record = Record::default();
        assert!(record.is_empty());
        connected(&mut record, T0, "s1", "a");
        // A registration goes after its 30 seconds; the session stays while it can be used
        record.prune(T0 + REGISTRATION_MS + 1, MARKER);
        assert!(record.registrations.is_empty() && record.sessions.contains_key("s1"));
        // An ended session stays until it could no longer be used, so that no permission is given for it
        record.end_session(T0 + HOUR, "s1", 0);
        record.confirmed(1);
        record.prune(T0 + 24 * HOUR, MARKER);
        assert_eq!(
            record.register(T0 + 24 * HOUR, "s1", T0 - 1000, T0 + 24 * HOUR + 1, "chat"),
            Err(Refused::SessionEnded)
        );
        record.prune(T0 + 24 * HOUR + 1, MARKER);
        assert!(record.is_empty(), "{record:?}");

        // A session the record first hears of at its end is kept until the time the caller gave
        record.end_session(T0, "unseen", T0 + HOUR);
        record.prune(T0 + HOUR, MARKER);
        assert_eq!(
            record.register(T0 + HOUR, "unseen", T0 - 1000, T0 + 2 * HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        record.prune(T0 + HOUR + 1, MARKER);
        assert!(record.is_empty());

        // The time of a revocation stays for as long as a session from before it can be shown; its operation ID
        // goes after 24 hours
        let id = op(T0, 1);
        record.revoke(T0, &id, T0).unwrap();
        record.prune(T0 + OPERATION_ID_MS, MARKER);
        assert!(record.operations.is_empty());
        assert_eq!(
            record.register(T0 + MARKER, "old", T0, T0 + MARKER + 1, "chat"),
            Err(Refused::SessionEnded)
        );
        record.prune(T0 + MARKER + 1, MARKER);
        assert!(record.is_empty());

        // A closing the alarm tries goes on past the 24 hours of its operation ID
        connected(&mut record, T0, "long", "a");
        record.sessions.get_mut("long").unwrap().expires_ms = T0 + 48 * HOUR;
        let id = op(T0, 2);
        let fixed = record.revoke(T0, &id, T0).unwrap().fixed;
        record.prune(T0 + OPERATION_ID_MS, MARKER);
        assert_eq!(
            record.revoke(T0 + OPERATION_ID_MS, &id, T0).unwrap_err(),
            OperationRefused::Expired
        );
        assert_eq!(record.due(T0 + OPERATION_ID_MS), fixed.notices);
        // The record is stored as JSON and read back as it was
        let text = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<Record>(&text).unwrap(), record);

        // The end of a session whose closing was given up is answered for 24 hours more, then dropped. The time
        // from which the record holds nothing is the one at which a prune leaves nothing
        let mut record = Record::default();
        connected(&mut record, T0, "s1", "a");
        record.sessions.get_mut("s1").unwrap().expires_ms = T0 + HOUR;
        record.end_session(T0 + 1, "s1", 0);
        assert_eq!(record.due(T0 + HOUR), []);
        assert_eq!(
            record.session_closing("s1").state,
            Closing::ExpiredUnconfirmed
        );
        let empty_at = record.empty_at_ms(MARKER);
        assert_eq!(empty_at, T0 + HOUR + OPERATION_ID_MS + 1);
        record.prune(empty_at - 2, MARKER);
        assert_eq!(
            record.session_closing("s1").state,
            Closing::ExpiredUnconfirmed
        );
        record.prune(empty_at, MARKER);
        assert!(record.is_empty(), "{record:?}");
        // With a revocation in it, the record stays for as long as the marker of the session store
        let mut record = Record::default();
        record.revoke(T0, &op(T0, 3), T0).unwrap();
        assert_eq!(record.empty_at_ms(MARKER), T0 + MARKER + 1);
        record.prune(T0 + MARKER + 1, MARKER);
        assert!(record.is_empty());
    }

    /// The end of a session the session store did not show: its order with a registration, a session made by
    /// logging in again, how long it is kept, and how many are kept.
    #[test]
    fn the_end_of_a_session_the_store_did_not_show() {
        // As long as a session can last, which is also how long the session store keeps a marker
        const LIMIT: u64 = 400 * 24 * HOUR;
        const MARKER: u64 = LIMIT;
        let notice_of = |fixed: &Fixed| {
            fixed
                .notices
                .iter()
                .map(|n| (n.room.room.clone(), n.sessions.clone()))
                .collect::<Vec<_>>()
        };

        // The end first, the registration after it: refused, for as long as the end is kept
        let mut record = Record::default();
        let fixed = record
            .end_unseen_session(T0, "gone", T0 + LIMIT, false)
            .unwrap();
        assert_eq!((fixed.state, fixed.notices.len()), (Closing::Complete, 0));
        assert_eq!(
            record.register(T0 + 1, "gone", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        record.prune(T0 + LIMIT, MARKER);
        assert_eq!(
            record.register(T0 + LIMIT, "gone", T0 - 1000, T0 + LIMIT + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        // ... and a session made by logging in again is another session: it connects
        let again = record
            .register(T0 + 2, "new", T0 + 1, T0 + HOUR, "chat")
            .unwrap();
        assert!(record
            .use_registration(T0 + 3, again.number, &room("a"), LIFE)
            .is_ok());
        assert_eq!(record.session_closing("new").state, Closing::Complete);

        // The registration first, the end before the room asks: the registration is void, and no later one is given
        let mut record = Record::default();
        let registered = record
            .register(T0, "s", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        assert_eq!(
            record
                .end_unseen_session(T0 + 1, "s", T0 + LIMIT, false)
                .unwrap()
                .state,
            Closing::Complete
        );
        assert_eq!(
            record.use_registration(T0 + 2, registered.number, &room("a"), LIFE),
            Err(Refused::SessionEnded)
        );
        assert_eq!(
            record.register(T0 + 3, "s", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );

        // The registration used, then the end: the room is told, as at the end of a session the store showed. The
        // record keeps the expiry it had, and the entry is not one of those the cap counts
        let mut record = Record::default();
        connected(&mut record, T0, "s", "a");
        let fixed = record
            .end_unseen_session(T0 + 1, "s", T0 + LIMIT, false)
            .unwrap();
        assert_eq!(fixed.state, Closing::Pending);
        assert_eq!(
            notice_of(&fixed),
            [("a".to_string(), Some(vec!["s".to_string()]))]
        );
        assert_eq!(
            (record.sessions["s"].expires_ms, record.sessions["s"].unseen),
            (T0 + 24 * HOUR, false)
        );
        // Said again, it fixes nothing new
        let before = record.clone();
        assert_eq!(
            record
                .end_unseen_session(T0 + 2, "s", T0 + LIMIT, false)
                .unwrap(),
            fixed
        );
        assert_eq!(record, before);

        // Kept until the time given, then dropped, and the record with it
        let mut record = Record::default();
        record
            .end_unseen_session(T0, "gone", T0 + LIMIT, false)
            .unwrap();
        assert_eq!(record.empty_at_ms(MARKER), T0 + LIMIT + 1);
        record.prune(T0 + LIMIT, MARKER);
        assert!(!record.is_empty());
        record.prune(T0 + LIMIT + 1, MARKER);
        assert!(record.is_empty());
        // Never for less than a session can last, whatever time is given: a Gate of before 2026-12-12 gives now plus
        // the configured TTL (a day here), and a session created under a longer TTL would outlast that
        assert_eq!(crate::unseen_end_until_ms(T0), T0 + LIMIT);
        record
            .end_unseen_session(T0, "short", T0 + 24 * HOUR, false)
            .unwrap();
        assert_eq!(record.sessions["short"].expires_ms, T0 + LIMIT);
        record.prune(T0 + LIMIT, MARKER);
        assert_eq!(
            record.register(T0 + LIMIT, "short", T0 - 1000, T0 + LIMIT + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        record.end_unseen_session(T0, "none", 0, false).unwrap();
        assert_eq!(record.sessions["none"].expires_ms, T0 + LIMIT);
        // A later time is kept as given
        record
            .end_unseen_session(T0, "long", T0 + LIMIT + HOUR, false)
            .unwrap();
        assert_eq!(record.sessions["long"].expires_ms, T0 + LIMIT + HOUR);

        // At most UNSEEN_ENDS_MAX of them. One more is refused and changes nothing
        let mut record = Record::default();
        for n in 0..UNSEEN_ENDS_MAX {
            record
                .end_unseen_session(T0, &format!("{n:022}"), T0 + LIMIT, false)
                .unwrap();
        }
        let full = record.clone();
        assert_eq!(
            record.end_unseen_session(T0, "one-more", T0 + LIMIT, false),
            Err(EndRefused::Full)
        );
        assert_eq!(record, full);
        // What the record holds then: under 8 KB as stored, and read back as it was
        let text = serde_json::to_string(&record).unwrap();
        assert!(text.len() < 8 * 1024, "{}", text.len());
        assert_eq!(serde_json::from_str::<Record>(&text).unwrap(), record);
        // One of them said again is answered, and is not a new entry
        assert_eq!(
            record
                .end_unseen_session(T0 + 1, &format!("{:022}", 0), T0 + LIMIT, false)
                .unwrap()
                .state,
            Closing::Complete
        );
        assert_eq!(record, full);
        // The cap is on these entries alone. A session the record has seen is ended, through the same call
        connected(&mut record, T0, "seen", "a");
        assert_eq!(
            record
                .end_unseen_session(T0 + 1, "seen", T0 + LIMIT, false)
                .unwrap()
                .state,
            Closing::Pending
        );
        // ... the end of a session the store showed is recorded
        record.end_session(T0 + 1, "shown", T0 + HOUR);
        assert_eq!(
            record.register(T0 + 2, "shown", T0 - 1000, T0 + HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        // ... and the user's other sessions connect
        let other = record
            .register(T0 + 2, "other", T0 + 1, T0 + HOUR, "chat")
            .unwrap();
        assert!(record
            .use_registration(T0 + 3, other.number, &room("b"), LIFE)
            .is_ok());
        assert_eq!(
            record.end_unseen_session(T0 + 4, "one-more", T0 + LIMIT, false),
            Err(EndRefused::Full)
        );
        // Once the kept ones are past their time, there is room again
        assert!(record
            .end_unseen_session(T0 + LIMIT + 1, "later", T0 + 2 * LIMIT, false)
            .is_ok());

        // A cookie that carried the session's expiry (signed with the rest): the end is kept until that expiry and
        // no longer, also when it is shorter than a session can last. A registration of the session is refused
        // until then; after it, the session has expired, and the entry is dropped
        let mut record = Record::default();
        let fixed = record
            .end_unseen_session(T0, "signed", T0 + 24 * HOUR, true)
            .unwrap();
        assert_eq!(
            (
                fixed.state,
                record.sessions["signed"].expires_ms,
                record.sessions["signed"].unseen
            ),
            (Closing::Complete, T0 + 24 * HOUR, true)
        );
        assert_eq!(
            record.register(T0 + 1, "signed", T0 - 1000, T0 + 24 * HOUR, "chat"),
            Err(Refused::SessionEnded)
        );
        assert_eq!(record.empty_at_ms(MARKER), T0 + 24 * HOUR + 1);
        record.prune(T0 + 24 * HOUR + 1, MARKER);
        assert!(record.is_empty());
        // Such entries are counted by the cap like the others while they are kept, and leave room once their
        // expiry has passed
        let mut record = Record::default();
        for n in 0..UNSEEN_ENDS_MAX {
            record
                .end_unseen_session(T0, &format!("{n:022}"), T0 + HOUR, true)
                .unwrap();
        }
        assert_eq!(
            record.end_unseen_session(T0 + 1, "one-more", T0 + HOUR, true),
            Err(EndRefused::Full)
        );
        assert!(record
            .end_unseen_session(T0 + HOUR + 1, "later", T0 + 2 * HOUR, true)
            .is_ok());
        // A session the record has seen keeps the expiry the record has, whatever the cookie says
        let mut record = Record::default();
        connected(&mut record, T0, "s", "a");
        record
            .end_unseen_session(T0 + 1, "s", T0 + 2 * HOUR, true)
            .unwrap();
        assert_eq!(record.sessions["s"].expires_ms, T0 + 24 * HOUR);
        // A retry of the closing says nothing signed (the site keeps and passes its value). Where the logout's call
        // reached the record and only the answer was lost, the retry finds the end and keeps its signed expiry...
        let mut record = Record::default();
        record
            .end_unseen_session(T0, "lost-answer", T0 + 24 * HOUR, true)
            .unwrap();
        record
            .end_unseen_session(T0 + 1, "lost-answer", T0 + 24 * HOUR, false)
            .unwrap();
        assert_eq!(
            (
                record.sessions["lost-answer"].expires_ms,
                record.sessions["lost-answer"].unseen
            ),
            (T0 + 24 * HOUR, true)
        );
        // ... where the call never reached it, the retry writes the end first, and it is kept for as long as a
        // session can last
        record
            .end_unseen_session(T0 + 1, "lost-call", T0 + 24 * HOUR, false)
            .unwrap();
        assert_eq!(
            (
                record.sessions["lost-call"].expires_ms,
                record.sessions["lost-call"].unseen
            ),
            (crate::unseen_end_until_ms(T0 + 1), true)
        );

        // A record stored before an entry said whether it was of this kind is read, as not of this kind
        let old = r#"{"last":0,"revoked_at_ms":null,"sessions":{"s":{"created_ms":0,"expires_ms":1800000003600000,"ended":true,"rooms":[]}},"registrations":{},"operations":{},"open":[],"last_closing":0}"#;
        assert!(!serde_json::from_str::<Record>(old).unwrap().sessions["s"].unseen);
    }

    /// A room leaves a session's list when the session's last connection in it closed, and the end of the session
    /// tells only the rooms that are left. A use the record carried out after the room looked keeps the room.
    #[test]
    fn a_room_the_session_left() {
        let mut record = Record::default();
        let in_a = connected(&mut record, T0, "s1", "a");
        let in_b = connected(&mut record, T0, "s1", "b");
        assert!(in_b > in_a);
        // A room not in the list, another session's, and an unknown session: nothing changes
        assert!(!record.leave("s1", &room("c"), in_b, LIFE));
        assert!(!record.leave("s2", &room("a"), in_b, LIFE));
        // The last connection in a closed
        assert!(record.leave("s1", &room("a"), in_a, LIFE));
        assert_eq!(record.rooms_of("s1"), [room("b")]);
        // Said again (a retry whose answer was lost): nothing more
        assert!(!record.leave("s1", &room("a"), in_a, LIFE));
        // The end of the session tells b alone
        let fixed = record.end_session(T0 + 5, "s1", T0 + HOUR);
        assert_eq!(
            fixed
                .notices
                .iter()
                .map(|notice| notice.room.clone())
                .collect::<Vec<_>>(),
            [room("b")]
        );
        // After the end, the list stays as the end fixed it
        assert!(!record.leave("s1", &room("b"), in_b, LIFE));
        assert_eq!(record.rooms_of("s1"), [room("b")]);

        // Two tabs in one room. The room says that the session left after the first tab's connection closed and
        // before it heard of the second's use: the second's use is numbered higher, and the room stays
        let mut record = Record::default();
        let first = connected(&mut record, T0, "s1", "a");
        let second = connected(&mut record, T0 + 1, "s1", "a");
        assert!(!record.leave("s1", &room("a"), first, LIFE));
        assert_eq!(record.rooms_of("s1"), [room("a")]);
        // Once the room saw the second's number too
        assert!(record.leave("s1", &room("a"), second, LIFE));
        assert!(record.rooms_of("s1").is_empty());
        // A reconnect after the room left: the use puts it back
        let again = connected(&mut record, T0 + 2, "s1", "a");
        assert_eq!(record.rooms_of("s1"), [room("a")]);
        assert!(again > second);

        // An older registration used after a newer one (two handshakes side by side): the numbers of uses follow
        // the order the record carries them out in, not the registrations'
        let mut record = Record::default();
        let older = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        let newer = record
            .register(T0, "s1", T0 - 1000, T0 + HOUR, "chat")
            .unwrap();
        let first = record
            .use_registration(T0 + 1, newer.number, &room("a"), LIFE)
            .unwrap()
            .number;
        let second = record
            .use_registration(T0 + 2, older.number, &room("a"), LIFE)
            .unwrap()
            .number;
        assert!(second > first && second > newer.number);
        assert!(!record.leave("s1", &room("a"), first, LIFE));

        // A notice fixed after a use covers the use's number, and a registration given after it is not covered
        let mut record = Record::default();
        let used = connected(&mut record, T0, "s1", "a");
        let notice = record
            .end_session(T0 + 1, "s1", T0 + HOUR)
            .notices
            .remove(0);
        assert_eq!(notice.number, used);
        let refusal = Refusal {
            user: "u".into(),
            sessions: notice.sessions,
            number: notice.number,
            until_ms: notice.refuse_until_ms,
            reason: notice.reason,
        };
        assert!(refusal.covers("u", "s1", used) && !refusal.covers("u", "s1", used + 1));

        // A revocation tells the rooms that are left
        let mut record = Record::default();
        let in_a = connected(&mut record, T0, "s1", "a");
        connected(&mut record, T0, "s1", "b");
        connected(&mut record, T0, "s2", "a");
        record.leave("s1", &room("a"), in_a, LIFE);
        let revoked = record.revoke(T0 + 10, &op(T0 + 10, 1), T0 + 10).unwrap();
        let told: Vec<_> = revoked
            .fixed
            .notices
            .iter()
            .map(|notice| (notice.room.clone(), notice.sessions.clone().unwrap()))
            .collect();
        assert_eq!(
            told,
            [
                (room("a"), vec!["s2".to_string()]),
                (room("b"), vec!["s1".to_string()])
            ]
        );
    }

    /// A record that a version without the numbers of uses wrote: its rooms do not leave until a use there gives
    /// them a number. The count of numbers goes on from the one that version kept.
    #[test]
    fn rooms_a_version_without_the_numbers_wrote() {
        let old = r#"{"last":7,"revoked_at_ms":null,"sessions":{"s1":{"created_ms":1,"expires_ms":1800003600000,"ended":false,"rooms":[{"route":"chat","room":"a"},{"route":"chat","room":"b"}]}},"registrations":{},"operations":{},"open":[],"last_closing":0}"#;
        let mut record: Record = serde_json::from_str(old).unwrap();
        // No lifetime yet: nothing leaves
        assert!(!record.leave("s1", &room("b"), UNKNOWN_USE - 1, LIFE));
        let registered = record.register(T0, "s1", 1, T0 + HOUR, "chat").unwrap();
        assert_eq!(registered.number, 8);
        let used = record
            .use_registration(T0, registered.number, &room("b"), LIFE)
            .unwrap();
        assert_eq!(
            used,
            Entered {
                number: 9,
                lifetime: LIFE
            }
        );
        // A room of an unknown number stays; one a use numbered again leaves
        assert!(!record.leave("s1", &room("a"), UNKNOWN_USE - 1, LIFE));
        assert!(record.leave("s1", &room("b"), used.number, LIFE));
        assert_eq!(record.rooms_of("s1"), [room("a")]);
        // The version of before reads what this one writes, and writes it back without the numbers and the
        // lifetime: read again here, its rooms are of unknown numbers, and a number of before changes nothing
        let written = serde_json::to_string(&record).unwrap();
        assert!(written.contains(r#""entered":["#) && written.contains(r#""lifetime":7"#));
        let mut value: serde_json::Value = serde_json::from_str(&written).unwrap();
        value["sessions"]["s1"]
            .as_object_mut()
            .unwrap()
            .remove("entered");
        value.as_object_mut().unwrap().remove("lifetime");
        value["sessions"]["s1"]["rooms"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"route": "chat", "room": "c"}));
        let mut record: Record = serde_json::from_value(value).unwrap();
        assert!(!record.leave("s1", &room("c"), used.number + 100, LIFE));
        let again = record.register(T0, "s1", 1, T0 + HOUR, "chat").unwrap();
        let used = record
            .use_registration(T0, again.number, &room("c"), LIFE + 1)
            .unwrap();
        assert_eq!(used.lifetime, LIFE + 1);
        assert!(!record.leave("s1", &room("a"), used.number + 100, LIFE + 1));
        assert!(!record.leave("s1", &room("c"), used.number, LIFE));
        assert!(record.leave("s1", &room("c"), used.number, LIFE + 1));
    }

    /// The record as a session's visited rooms grow while the rooms it is in now stay two: its size and the rooms
    /// its end tells stay the same.
    #[test]
    fn many_rooms_visited_and_two_kept() {
        let mut sizes = Vec::new();
        for visited in [0usize, 10, 100, 1000] {
            let mut record = Record::default();
            connected(&mut record, T0, "s1", "kept-1");
            connected(&mut record, T0, "s1", "kept-2");
            for n in 0..visited {
                let number = connected(&mut record, T0 + 1, "s1", &format!("visited-{n}"));
                assert!(record.leave("s1", &room(&format!("visited-{n}")), number, LIFE));
            }
            record.prune(T0 + 1 + REGISTRATION_MS + 1, 400 * 24 * HOUR);
            sizes.push(serde_json::to_string(&record).unwrap().len());
            assert_eq!(
                record
                    .end_session(T0 + 1 + REGISTRATION_MS + 2, "s1", T0 + HOUR)
                    .notices
                    .len(),
                2
            );
        }
        // The count of numbers is the only thing that grows: a few digits
        assert!(
            sizes.iter().all(|size| size.abs_diff(sizes[0]) < 8),
            "{sizes:?}"
        );
    }

    /// A record that held nothing is deleted, and the next one counts from 0 again. A room's message that the
    /// session left, sent under the record before and arriving late, does not take out the room that a use of the
    /// new record put in with the same number: the end of the session tells the room before it is `Complete`.
    #[test]
    fn a_late_leave_after_the_record_was_made_again() {
        let marker_ms = 400 * 24 * HOUR;
        // A session whose expiry the record has as one day (a TTL cap of a deploy), stored for three
        let mut record = Record::default();
        let registered = record
            .register(T0, "s1", T0 - 1000, T0 + 24 * HOUR, "chat")
            .unwrap();
        let before = record
            .use_registration(T0, registered.number, &room("a"), 11)
            .unwrap();
        assert_eq!(
            before,
            Entered {
                number: 2,
                lifetime: 11
            }
        );
        // Its last connection closes just before the day is over; the room's message is still on its way. At the
        // day the record holds nothing, and its object deletes it
        record.prune(T0 + 24 * HOUR + 1, marker_ms);
        assert!(record.is_empty());
        // The next call finds no record: a new one, under the restored TTL, and a reconnect to the same room is
        // given the same number in another lifetime
        let mut record = Record::default();
        let registered = record
            .register(T0 + 24 * HOUR + 2, "s1", T0 - 1000, T0 + 72 * HOUR, "chat")
            .unwrap();
        let after = record
            .use_registration(T0 + 24 * HOUR + 2, registered.number, &room("a"), 12)
            .unwrap();
        assert_eq!(
            after,
            Entered {
                number: 2,
                lifetime: 12
            }
        );
        // The late message of before changes nothing
        assert!(!record.leave("s1", &room("a"), before.number, before.lifetime));
        assert_eq!(record.rooms_of("s1"), [room("a")]);
        // The logout tells the room, and is Pending until it confirms
        let fixed = record.end_session(T0 + 24 * HOUR + 3, "s1", T0 + 72 * HOUR);
        assert_eq!(fixed.state, Closing::Pending);
        assert_eq!(
            fixed
                .notices
                .iter()
                .map(|notice| notice.room.clone())
                .collect::<Vec<_>>(),
            [room("a")]
        );
        // Kept through the round trip of storage
        let mut record: Record =
            serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
        assert!(!record.leave("s1", &room("a"), after.number, 11));
    }
}
