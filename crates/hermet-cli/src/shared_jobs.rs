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

/// The memory a build can take, in bytes: what is available on the machine, or what is left under the limit of the
/// container (or another cgroup) this runs in when that is less. `None` when it is not known.
#[cfg(target_os = "linux")]
fn memory() -> Option<u64> {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let available = available_memory(&read("/proc/meminfo"));
    let left = left_in_cgroups(&read("/proc/self/cgroup"), Path::new("/sys/fs/cgroup"));
    available.into_iter().chain(left).min()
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

/// What the cgroups in `own` (`/proc/self/cgroup`) and the ones they are in leave, version 2 or 1: the smallest of their
/// limits less what is used. In a container the path can be the one on the host, which is not there: its own limit is
/// then at the top of `mounted`.
#[cfg(target_os = "linux")]
fn left_in_cgroups(own: &str, mounted: &Path) -> Option<u64> {
    own.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ':').skip(1);
            let (controllers, path) = (fields.next()?, fields.next()?);
            let (top, files) = if controllers.is_empty() {
                (mounted.to_path_buf(), &CGROUP_2)
            } else if controllers.split(',').any(|c| c == "memory") {
                (mounted.join("memory"), &CGROUP_1)
            } else {
                return None;
            };
            Path::new(path.trim_start_matches('/'))
                .ancestors()
                .filter_map(|group| files.left(&top.join(group)))
                .min()
        })
        .min()
}

/// Where a version of cgroups writes down the memory of a group.
#[cfg(target_os = "linux")]
struct CgroupFiles {
    limit: &'static str,
    used: &'static str,
    /// The entries of `memory.stat` that are used but given back when a program needs memory: the cached files, and what
    /// the kernel keeps about files. `MemAvailable` counts them as available too. A file in memory (tmpfs) is not in them
    given_back: &'static [&'static str],
}

#[cfg(target_os = "linux")]
const CGROUP_2: CgroupFiles = CgroupFiles {
    limit: "memory.max",
    used: "memory.current",
    given_back: &["active_file", "inactive_file", "slab_reclaimable"],
};

#[cfg(target_os = "linux")]
const CGROUP_1: CgroupFiles = CgroupFiles {
    limit: "memory.limit_in_bytes",
    used: "memory.usage_in_bytes",
    given_back: &["total_active_file", "total_inactive_file"],
};

#[cfg(target_os = "linux")]
impl CgroupFiles {
    /// `None` without a limit: "max" in version 2, and version 1 has a number larger than any memory for it.
    fn left(&self, group: &Path) -> Option<u64> {
        let read = |file: &str| std::fs::read_to_string(group.join(file)).ok();
        let number = |file: &str| read(file)?.trim().parse::<u64>().ok();
        let limit = number(self.limit)?;
        let given_back: u64 = read("memory.stat")
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(name, _)| self.given_back.contains(name))
            .filter_map(|(_, bytes)| bytes.trim().parse::<u64>().ok())
            .sum();
        let used = number(self.used).unwrap_or(0).saturating_sub(given_back);
        Some(limit.saturating_sub(used))
    }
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
    fn the_memory_is_what_the_smallest_limit_leaves() {
        assert_eq!(
            available_memory("MemTotal:       16473912 kB\nMemAvailable:    1500000 kB\n"),
            Some(1_536_000_000)
        );
        assert_eq!(available_memory(""), None);
        assert!(memory().is_some());

        let mounted = env::temp_dir().join(format!("hermet-cgroup-{}", std::process::id()));
        let file = |path: &str, text: &str| {
            let path = mounted.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        // Version 2: its own, and the ones above it
        file("a/b/memory.max", "max\n");
        assert_eq!(left_in_cgroups("0::/a/b\n", &mounted), None);
        file("a/memory.max", "1500000000\n");
        assert_eq!(left_in_cgroups("0::/a/b\n", &mounted), Some(1_500_000_000));
        assert_eq!(left_in_cgroups("0::/\n", &mounted), None);
        // A container: the limit is at the top, whatever the path says
        file("memory.max", "1200000000\n");
        for path in ["/", "/not/here", "/../outside"] {
            assert_eq!(
                left_in_cgroups(&format!("0::{path}\n"), &mounted),
                Some(1_200_000_000)
            );
        }
        // What is used counts, without the cached files: of the 2.5 GB of this container 1.1 GB are left
        file("memory.max", "2500000000\n");
        file("memory.current", "2200000000\n");
        file("memory.stat", "anon 1300000000\nfile 800000000\nshmem 100000000\nactive_file 300000000\ninactive_file 400000000\nslab_reclaimable 100000000\nslab 120000000\n");
        assert_eq!(left_in_cgroups("0::/\n", &mounted), Some(1_100_000_000));
        // More in use than the limit, as after the limit was lowered
        file("memory.current", "4000000000\n");
        assert_eq!(left_in_cgroups("0::/\n", &mounted), Some(0));

        // Version 1, by the line of the memory controller
        file("memory/c/memory.limit_in_bytes", "900000000\n");
        file("memory/memory.limit_in_bytes", "9223372036854771712\n");
        assert_eq!(
            left_in_cgroups("5:cpu,cpuacct:/x\n4:memory:/c\n", &mounted),
            Some(900_000_000)
        );
        assert_eq!(left_in_cgroups("5:cpu,cpuacct:/c\n", &mounted), None);
        file("memory/c/memory.usage_in_bytes", "500000000\n");
        file(
            "memory/c/memory.stat",
            "active_file 1\ntotal_inactive_file 150000000\ntotal_active_file 50000000\n",
        );
        assert_eq!(
            left_in_cgroups("4:memory:/c\n", &mounted),
            Some(600_000_000)
        );
        std::fs::remove_dir_all(&mounted).unwrap();
    }
}
