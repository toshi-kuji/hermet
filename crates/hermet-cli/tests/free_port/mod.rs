//! A port for a test that starts `hermet dev` or Wrangler on a port it names.

use std::{
    net::TcpListener,
    sync::atomic::{AtomicU16, Ordering},
};

/// A port on 127.0.0.1 that is free now and that no other test of this process is given.
///
/// The site is built before the port is used, and each new build frees it for a moment. A port the operating system chose
/// (port 0) can go to another process in that time: the system hands out the same ports to all who ask, the admin port of
/// every `hermet dev` among them. So these are below the ports Linux (from 32768) and macOS (from 49152) choose from.
pub fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    // Each test process starts at a place of its own, for test runs at the same time
    let start = (std::process::id() % 600) as u16 * 20;
    for _ in 0..12000 {
        let port = 20000 + (start + NEXT.fetch_add(1, Ordering::Relaxed)) % 12000;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free port from 20000 to 31999");
}
