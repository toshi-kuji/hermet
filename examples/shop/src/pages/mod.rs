// One module per page: product.rs holds the Rust, product.html the HTML (plan chapter 15, D11).
pub mod product;
pub mod about;
pub mod login;
pub mod members;
pub mod product_list;
pub mod cart;
pub mod maintenance;
pub mod offers;
#[cfg(feature = "local-checks")]
pub mod island_timeout;
#[cfg(feature = "local-checks")]
pub mod direct_check;
#[cfg(feature = "local-checks")]
pub mod island_twice;
