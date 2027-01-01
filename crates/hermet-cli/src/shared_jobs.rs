//! Whether `hermet build` and `hermet deploy` compile the Worker and the render program at the same time, and the one
//! limit on the jobs of both (Issue #758).
//!
//! The limit is a jobserver, which Cargo takes from the program that starts it: a pool of tokens, one for each job. A Cargo
//! runs one job without a token, so for N jobs in all there are N - 2 while both run, and N - 1 when one has ended.

use std::{env, path::Path, process::Command};

use hermet_build::prerender;

/// With less memory than this, the two are compiled one after the other, which needs less. hermet.build was built at the
/// same time within 1.3 GB and one after the other within 1.1 GB (Linux, 4 cores, 2027-01-01). Provisional: a larger site
/// can need more, so this lowers the risk of running out of memory and does not rule it out.
const ENOUGH_MEMORY: u64 = 2_000_000_000;

pub(crate) struct SharedJobs(jobserver::Client);

impl SharedJobs {
    /// `None`: one after the other, as the site's settings for Cargo, the memory or a jobserver from outside ask for.
    pub(crate) fn for_site(dir: &Path) -> Option<SharedJobs> {
        let jobs = hermet_build::cargo_jobs(dir)?;
        if jobs < 2 || started_with_jobserver() || memory().is_some_and(|m| m < ENOUGH_MEMORY) {
            return None;
        }
        SharedJobs::new(jobs).ok()
    }

    /// `jobs`: 2 or more.
    fn new(jobs: usize) -> std::io::Result<SharedJobs> {
        // The token taken here is the one that goes back when the first of the two has ended. Not made with one fewer and
        // added to: on Windows a pool takes no more tokens than it was made with
        let pool = jobserver::Client::new(jobs - 1)?;
        pool.acquire_raw()?;
        Ok(SharedJobs(pool))
    }
}

impl prerender::SharedJobs for SharedJobs {
    fn give_to(&self, command: &mut Command) {
        self.0.configure(command);
    }

    fn one_ended(&self) {
        // Without it the other Cargo runs one job fewer. The second call, when both have ended, has nobody to run more
        let _ = self.0.release_raw();
    }
}

/// Started by a make, or a Cargo, that has a limit of its own: a second pool would run more jobs than it allows.
fn started_with_jobserver() -> bool {
    ["CARGO_MAKEFLAGS", "MAKEFLAGS", "MFLAGS"].iter().any(|k| {
        env::var_os(k).is_some_and(|flags| flags.to_string_lossy().contains("--jobserver-"))
    })
}

/// The memory a build can take, in bytes: what is available on the machine, or the limit of the container (or another
/// cgroup) this runs in when that is less. `None` when it is not known.
#[cfg(target_os = "linux")]
fn memory() -> Option<u64> {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let available = available_memory(&read("/proc/meminfo"));
    let limit = cgroup_limit(&read("/proc/self/cgroup"), Path::new("/sys/fs/cgroup"));
    available.into_iter().chain(limit).min()
}

/// `MemAvailable` of `/proc/meminfo`.
#[cfg(target_os = "linux")]
fn available_memory(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib * 1024)
}

/// The smallest memory limit of the cgroups in `own` (`/proc/self/cgroup`) and of the ones they are in, version 2
/// (`memory.max`) or 1 (`memory.limit_in_bytes`). In a container the path can be the one on the host, which is not there:
/// its own limit is then at the top of `mounted`.
#[cfg(target_os = "linux")]
fn cgroup_limit(own: &str, mounted: &Path) -> Option<u64> {
    own.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ':').skip(1);
            let (controllers, path) = (fields.next()?, fields.next()?);
            let (top, file) = if controllers.is_empty() {
                (mounted.to_path_buf(), "memory.max")
            } else if controllers.split(',').any(|c| c == "memory") {
                (mounted.join("memory"), "memory.limit_in_bytes")
            } else {
                return None;
            };
            Path::new(path.trim_start_matches('/'))
                .ancestors()
                .filter_map(|group| {
                    // "max" in version 2: no limit. Version 1 has a number larger than any memory for it
                    let text = std::fs::read_to_string(top.join(group).join(file)).ok()?;
                    text.trim().parse::<u64>().ok()
                })
                .min()
        })
        .min()
}

#[cfg(windows)]
fn memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is this function's own, with its size in `dwLength` as the call asks for
    let known = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    known.then_some(status.ullAvailPhys)
}

/// Not read on macOS: no Mac that Rust's toolchain supports has so little.
#[cfg(not(any(target_os = "linux", windows)))]
fn memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// N jobs in all: each Cargo runs one without a token, so N - 2 tokens while both run, N - 1 after that.
    #[test]
    fn the_two_cargos_run_as_many_jobs_as_one() {
        for jobs in [2, 4] {
            let shared = SharedJobs::new(jobs).unwrap();
            assert_eq!(shared.0.available().unwrap(), jobs - 2);
            prerender::SharedJobs::one_ended(&shared);
            assert_eq!(shared.0.available().unwrap(), jobs - 1);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_memory_is_the_smallest_limit() {
        assert_eq!(
            available_memory("MemTotal:       16473912 kB\nMemAvailable:    1500000 kB\n"),
            Some(1_536_000_000)
        );
        assert_eq!(available_memory(""), None);
        assert!(memory().is_some());

        let mounted = env::temp_dir().join(format!("hermet-cgroup-{}", std::process::id()));
        let limit = |path: &str, text: &str| {
            let path = mounted.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        // Version 2: its own, and the ones above it
        limit("a/b/memory.max", "max\n");
        assert_eq!(cgroup_limit("0::/a/b\n", &mounted), None);
        limit("a/memory.max", "1500000000\n");
        assert_eq!(cgroup_limit("0::/a/b\n", &mounted), Some(1_500_000_000));
        assert_eq!(cgroup_limit("0::/\n", &mounted), None);
        // A container: the limit is at the top, whatever the path says
        limit("memory.max", "1200000000\n");
        for path in ["/", "/not/here", "/../outside"] {
            assert_eq!(
                cgroup_limit(&format!("0::{path}\n"), &mounted),
                Some(1_200_000_000)
            );
        }
        // Version 1, by the line of the memory controller
        limit("memory/c/memory.limit_in_bytes", "900000000\n");
        limit("memory/memory.limit_in_bytes", "9223372036854771712\n");
        assert_eq!(
            cgroup_limit("5:cpu,cpuacct:/x\n4:memory:/c\n", &mounted),
            Some(900_000_000)
        );
        assert_eq!(cgroup_limit("5:cpu,cpuacct:/c\n", &mounted), None);
        std::fs::remove_dir_all(&mounted).unwrap();
    }
}
