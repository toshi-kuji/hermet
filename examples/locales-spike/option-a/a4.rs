// Option A, fourth form: the function returns `impl Trait`, and the associated type is read from what it returns.
#![allow(dead_code)]
use std::marker::PhantomData;
pub struct ServerIsland<L>(PhantomData<L>);
pub struct Lang;
pub trait Witness { type Locale; }
pub struct Of<L>(PhantomData<L>);
impl<L> Witness for Of<L> { type Locale = L; }
fn witness_of<L, R>(_f: fn(ServerIsland<L>) -> R) -> Of<L> { Of(PhantomData) }
pub trait Islands { fn witness() -> impl Witness; }
pub trait SameAs<L> {}
impl<L> SameAs<L> for L {}

fn cart(_ctx: ServerIsland<Lang>) -> u32 { 0 }
struct View;
impl Islands for View {
    fn witness() -> impl Witness { witness_of(cart as fn(_) -> _) }
}
// The page's side: the Island's language type has to be the page's
fn page<V: Islands, L>() where <<V as Islands>::witness(..) as Witness>::Locale: SameAs<L> {}
fn main() { page::<View, Lang>(); }
