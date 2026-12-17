// Option A, first form: the template's trait has the language type as an associated type, taken from the Island's
// function. The macro knows the function only by its path, so it has to name the type of the function's argument.
#![allow(dead_code)]
use std::marker::PhantomData;
pub struct ServerIsland<L>(PhantomData<L>);
pub struct Lang;
pub trait IslandRender { type Locale; }
impl<L, R> IslandRender for fn(ServerIsland<L>) -> R { type Locale = L; }

pub trait Islands { type Locale; }

fn cart(_ctx: ServerIsland<Lang>) -> u32 { 0 }

struct View;
// What `template!(View, "…", islands { "cart": cart })` would have to write:
impl Islands for View {
    type Locale = <typeof(cart) as IslandRender>::Locale;
}
fn main() {}
