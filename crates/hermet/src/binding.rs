//! Typed binding names: which storage a name is, in its type.
//!
//! A site configured in Rust (`cloudflare.rs`) gets one constant per storage binding from its build
//! (`hermet::bindings!()`): `CATALOG: D1`, `SESSIONS: Kv`, `FILES: R2`, `MAIL: Email` for a binding that sends email, `BRAKE: RateLimit` for a Rate Limiting binding, `JOBS: Queue` for a binding that sends to a queue, and `COUNTER: DurableObject` for a Durable Object binding
//! (a queue the site receives from gets a `Consumer` constant, which is not a binding). The places that take a binding of one kind
//! (`App::shared_d1`, `Sessions::kv`, `App::shared_r2`, `Bindings::d1`, ...) take that kind's type, so a KV constant passed
//! where a D1 is expected does not compile.
//!
//! A plain name is still accepted everywhere (a site with wrangler.toml writes the names itself); it says nothing about
//! the kind, as before:
//! - where a binding is declared in the App manifest (`App::shared_d1`, `Sessions::kv`, ...), a `&'static str`, as those
//!   always took (`impl Into<D1>`);
//! - where a binding is used at run time (`Bindings::d1`, `Shared::all`, `File::r2`, ...), any string, borrowed or owned,
//!   as those always took (`impl BindingName<D1>`): a name that arrives as a function argument or is built at run time.

macro_rules! binding {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name(&'static str);

        impl $name {
            /// A binding of this kind called `name` (the generated constants are made with this).
            pub const fn binding(name: &'static str) -> Self {
                $name(name)
            }

            /// The binding name (`env.NAME` in the Worker).
            pub const fn name(self) -> &'static str {
                self.0
            }
        }

        impl From<&'static str> for $name {
            fn from(name: &'static str) -> Self {
                $name(name)
            }
        }
    };
}

/// What names a binding of kind `K` (`D1`, `Kv`, `R2`, `Email`, `RateLimit`, `Queue`, `DurableObject`) where one is used at run time: the typed constant of that kind,
/// or a plain string of any lifetime (`&str`, `&String`, `String`). A typed constant of another kind is not one, so it
/// does not compile.
pub trait BindingName<K> {
    fn binding_name(&self) -> &str;
}

macro_rules! names {
    ($kind:ident) => {
        impl BindingName<$kind> for $kind {
            fn binding_name(&self) -> &str {
                self.0
            }
        }
        impl BindingName<$kind> for &str {
            fn binding_name(&self) -> &str {
                self
            }
        }
        impl BindingName<$kind> for &String {
            fn binding_name(&self) -> &str {
                self
            }
        }
        impl BindingName<$kind> for String {
            fn binding_name(&self) -> &str {
                self
            }
        }
    };
}

binding!(
    /// The name of a D1 database binding.
    D1
);
names!(D1);
names!(Kv);
names!(R2);
binding!(
    /// The name of a KV namespace binding.
    Kv
);
binding!(
    /// The name of an R2 bucket binding.
    R2
);
binding!(
    /// The name of a binding that sends email (Cloudflare Email Service).
    Email
);
names!(Email);
binding!(
    /// The name of a Rate Limiting binding.
    RateLimit
);
names!(RateLimit);
binding!(
    /// The name of a binding that sends to a queue (Cloudflare Queues).
    Queue
);
names!(Queue);
binding!(
    /// The name of a Durable Object binding: the objects of one class the Worker exports (Cloudflare Durable Objects).
    ///
    /// This is the binding's name, not the class. The class is a type of the site's that implements workers-rs's
    /// `worker::DurableObject` trait, which has the same name: in the file of the class, bring the trait in
    /// (`use worker::*;` or `use worker::DurableObject;`) and name this type by its path where both are needed.
    DurableObject
);
names!(DurableObject);

/// A queue the site receives from: the site's name for it and the queue's name at Cloudflare in the mode being built.
///
/// It is not a binding (a Worker that only receives has none). The build writes one constant per
/// `triggers::queue(NAME)` of `cloudflare.rs` next to the binding constants (`hermet::bindings!()`), and
/// `App::consumer` takes it. The queue's name may differ per mode; the site's name does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consumer {
    name: &'static str,
    queue: &'static str,
}

impl Consumer {
    /// The consumer called `name` in the site, receiving from the queue `queue` (the generated constants are made with this).
    pub const fn of(name: &'static str, queue: &'static str) -> Self {
        Consumer { name, queue }
    }

    /// The site's name for the consumer.
    pub const fn name(self) -> &'static str {
        self.name
    }

    /// The queue's name at Cloudflare in the mode being built.
    pub const fn queue(self) -> &'static str {
        self.queue
    }
}

/// The typed constants of the site's storage, email, Rate Limiting, queue and Durable Object bindings and of the queues it receives from, written by the build (`hermet_build::run_site`) from `cloudflare.rs`.
/// Use it inside a module of the site:
///
/// ```ignore
/// pub mod bindings {
///     hermet::bindings!();
/// }
/// // bindings::CATALOG is a hermet::D1
/// ```
///
/// The constants are those of the mode being built. Every mode must give a name the same kind (`hermet check` reports
/// modes that do not), so the site's code means the same thing in each; what a name connects to may differ per mode.
/// A site with wrangler.toml gets no constants (the file is there and empty).
#[macro_export]
macro_rules! bindings {
    () => {
        include!(concat!(env!("OUT_DIR"), "/hermet_bindings.rs"));
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_name_is_accepted_as_any_kind_and_a_typed_one_keeps_its_name() {
        fn takes_d1(name: impl Into<D1>) -> &'static str {
            name.into().name()
        }
        const CATALOG: D1 = D1::binding("CATALOG");
        assert_eq!(takes_d1(CATALOG), "CATALOG");
        assert_eq!(takes_d1("SHOP_DB"), "SHOP_DB");
        assert_eq!((Kv::binding("S").name(), R2::binding("F").name(), Email::binding("M").name()), ("S", "F", "M"));
    }

    /// Where a binding is used at run time, a name of any lifetime is accepted as it was before the typed constants:
    /// a borrowed argument, a string built on the spot, an owned one.
    #[test]
    fn a_borrowed_or_owned_name_is_accepted_where_a_binding_is_used() {
        fn uses_r2(bucket: impl BindingName<R2>) -> String {
            bucket.binding_name().to_string()
        }
        fn passes_its_argument_on(bucket: &str) -> String {
            uses_r2(bucket)
        }
        let built = format!("FILES_{}", 2);
        assert_eq!(passes_its_argument_on(&built), "FILES_2");
        assert_eq!(uses_r2(&built), "FILES_2");
        assert_eq!(uses_r2(built.clone()), "FILES_2");
        assert_eq!(uses_r2(built.as_str()), "FILES_2");
        assert_eq!(uses_r2("FILES"), "FILES");
        assert_eq!(uses_r2(R2::binding("FILES")), "FILES");
    }
}
