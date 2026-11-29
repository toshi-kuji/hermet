//! Checks the finished HTML and `_headers` in the public directory (default `.hermet/public`) before deploy (plan 5.8).
//! Implemented by hermet_build::prerender::diagnose_public. The same check static generation runs before publishing.
fn main() -> std::process::ExitCode {
    hermet_build::prerender::check_public_main()
}
