// One module per page: the .rs holds the view and its load, the .html its HTML (plan chapter 15, D11).
pub mod article;
pub mod home;
pub mod login;
pub mod post_new;
pub mod post_saved;
pub mod review;
#[cfg(feature = "local-checks")]
pub mod route_check;
pub mod tag;
