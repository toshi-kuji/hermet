// One module per page: product.rs holds the Rust, product.html the HTML (plan chapter 15, D11).
pub mod about;
pub mod cart;
#[cfg(feature = "local-checks")]
pub mod direct_check;
#[cfg(feature = "local-checks")]
pub mod island_timeout;
#[cfg(feature = "local-checks")]
pub mod island_twice;
pub mod login;
pub mod maintenance;
pub mod members;
pub mod offers;
pub mod product;
pub mod product_list;
