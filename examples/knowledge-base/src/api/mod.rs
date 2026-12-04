//! The entry points that are not pages: the login, posting and approval forms, the search API and the CSV download.
pub mod auth;
#[cfg(feature = "local-checks")]
pub mod only_for_check;
pub mod posts;
pub mod posting;
pub mod review;
pub mod search;
