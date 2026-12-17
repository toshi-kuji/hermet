// Option A, third form: `wire` is generic over the page's language type and asks, in its bounds, that the Island's
// function takes that type. The body is checked for every language type at once, so an Island that names one type
// is refused where it is written, on every site.
#![allow(dead_code)]
use std::marker::PhantomData;
pub struct ServerIsland<L>(PhantomData<L>);
pub struct NoLocale;
pub struct Lang;
pub struct Registry<L>(PhantomData<L>);
pub trait IslandFor<L, Form> {}
impl<L, R, F: Fn(ServerIsland<L>) -> R> IslandFor<L, (L,)> for F {}
impl<L, R, F: Fn(ServerIsland<NoLocale>) -> R> IslandFor<L, ()> for F {}
impl<L> Registry<L> {
    pub fn add<Form, F: IslandFor<L, Form>>(&mut self, _f: F) {}
}
pub trait Islands { fn wire<L>(islands: &mut Registry<L>); }

fn cart(_ctx: ServerIsland<Lang>) -> u32 { 0 }
struct View;
impl Islands for View {
    fn wire<L>(islands: &mut Registry<L>) { islands.add(cart); }
}
fn main() {}
