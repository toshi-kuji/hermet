//! This site's member types (plan 7.3). The site names them; session.rs decides which type a session gets.

use hermet::Member;

/// Regular member
pub const REGULAR: Member = Member::new("regular");
/// VIP member
pub const VIP: Member = Member::new("vip");
