// Option A, second form: the type is asked of a value through a function, and the associated type is `_`.
#![allow(dead_code)]
use std::marker::PhantomData;
pub struct ServerIsland<L>(PhantomData<L>);
pub struct Lang;
pub trait Islands { type Locale; }
fn cart(_ctx: ServerIsland<Lang>) -> u32 { 0 }
struct View;
impl Islands for View {
    type Locale = _;
}
fn main() {}
