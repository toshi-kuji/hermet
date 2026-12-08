// One module per page: note.rs holds the Rust, note.html the HTML (plan chapter 15, D11).
// plain.html and terms.html have no module: each is a page made of the HTML file alone, named in the manifest.
pub mod about;
pub mod built;
pub mod framed;
pub mod note;
pub mod on_request;
