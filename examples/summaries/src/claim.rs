//! Who may ask the model for a post: the SQL of one attempt.
//!
//! Cloudflare can deliver a message again while the first delivery is still at work, and each call to the model is
//! billed. So a delivery takes the post before it calls, for [`SECONDS`], and the number of the attempt (`asked`) says
//! whose answer is saved. The statements are here by themselves so that `tests/e2e.rs` can run two attempts that overlap.

/// How long an attempt holds a post. Not longer than the queue's `retry_delay` in cloudflare.rs: an attempt that was
/// stopped halfway releases nothing, and the next delivery must find the post free. A call that takes longer than this
/// can be made a second time.
pub const SECONDS: u32 = 60;

/// Takes the post (`?1`) for `?2` seconds. Gives its text and the number of the attempt, or no row when the post is
/// finished, gone, or held by another attempt.
pub const TAKE: &str = "UPDATE posts SET asked = asked + 1, held_until = unixepoch() + ?2 WHERE id = ?1 AND state = 'waiting' AND held_until <= unixepoch() RETURNING text, asked";

/// Whether the post (`?1`) still waits. After [`TAKE`] gave no row, it does when another attempt holds it.
pub const WAITS: &str = "SELECT id FROM posts WHERE id = ?1 AND state = 'waiting'";

/// Saves the summary (`?3`) of the attempt `?2`, unless a later attempt has taken the post (`?1`).
pub const SAVE: &str = "UPDATE posts SET summary = ?3, state = 'done' WHERE id = ?1 AND asked = ?2";

/// Lets the next delivery take the post (`?1`) at once, after the attempt `?2` failed.
pub const RELEASE: &str = "UPDATE posts SET held_until = 0 WHERE id = ?1 AND asked = ?2";
