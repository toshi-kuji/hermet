//! The member types of this site (plan 7.3).
use hermet::Member;

/// A writer who has logged in. A browser with its own author ID, the only kind that can post
pub const WRITER: Member = Member::new("writer");

/// The sample authors alice, bob and carol. Anyone can sign in under those names, so they are read-only:
/// they can download the sample posts as CSV, and cannot open the posting pages or send the form
pub const DEMO: Member = Member::new("demo");

/// The editor, who approves submitted posts. Not a writer (an editor does not approve their own posts).
/// Who it is: the name the Secret EDITOR_NAME holds (src/api/auth.rs)
pub const EDITOR: Member = Member::new("editor");
