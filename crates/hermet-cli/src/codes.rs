//! Hermet's own words for the error codes of Cloudflare's API whose cause and fix it knows (Issue #325).
//!
//! What a code means is taken from Cloudflare's documentation ("Errors", Errors on Worker upload, and "Limits"; read
//! on 2026-12-14). A code is explained only where that meaning names one cause and the change that removes it; the
//! others are left to the status, the code and, where it may be shown, Cloudflare's message.
//!
//! An explanation is chosen by the numeric code alone, and the facts it adds are what Hermet sent (the sizes of the
//! modules, the names and sizes of the text variables of `cloudflare.rs`), never text of the answer and never the value
//! of a secret. So it is shown also for a request that carried a secret, whose answer is not shown at all.

/// The code for a token without the permission a call takes.
pub(crate) const REFUSED: i64 = crate::access::REFUSED;
/// The code for a Worker whose top-level code failed when Cloudflare loaded it to check the upload: an error thrown
/// there, more than 1 second of CPU time, or more than 128 MB of memory, as Cloudflare names them ("Validation Errors").
pub(crate) const STARTUP_FAILED: i64 = 10021;
/// The code for a Worker larger than Cloudflare takes: 64 MiB uncompressed, on every plan.
pub(crate) const TOO_LARGE: i64 = 10027;
/// The code for a change of a resource while another change of it runs.
pub(crate) const BUSY: i64 = 10035;
/// The code for an account that has as many Workers as its plan allows (100 on Workers Free, 500 on Workers Paid).
pub(crate) const TOO_MANY_WORKERS: i64 = 10037;
/// The code for a variable or secret larger than Cloudflare takes (5 KB).
pub(crate) const VALUE_TOO_LARGE: i64 = 10054;
/// 5 KB read as 5,000 bytes and as 5,120: Cloudflare writes "5 KB" and does not say which. A variable above the
/// second is over the limit either way, one at or below the first is under it, and one between is said to be close
const KB5_LOW: usize = 5000;
pub(crate) const KB5_HIGH: usize = 5 * 1024;
/// The code for a Worker with more variables and secrets than Cloudflare takes (64 on Workers Free, 128 on Workers
/// Paid; text variables and secrets counted together).
pub(crate) const TOO_MANY_VALUES: i64 = 10055;

/// What a Worker upload sent, for the explanations that name it.
pub(crate) struct Upload<'a> {
    /// The Worker's name
    pub(crate) worker: &'a str,
    /// Each module's name and size in bytes
    pub(crate) modules: Vec<(&'a str, usize)>,
    /// Each text variable's name and the size of its value in bytes (`Resolved::var_sizes`)
    pub(crate) vars: Vec<(String, usize)>,
    /// The number of secrets the upload set itself (a Worker's first session key)
    pub(crate) secrets: usize,
}

/// The explanations for the codes of a refused Worker upload, one line each, in the order of the codes. Empty when
/// none of them is one Hermet explains.
pub(crate) fn upload(codes: &[i64], sent: &Upload) -> Vec<String> {
    let mut lines = Vec::new();
    for code in unique(codes) {
        let line = match code {
            REFUSED => format!("the token may not upload the Worker {}. This takes the permission Workers Scripts: Edit on the account (a token that may only read passes the check before the upload). A token for chosen Workers only cannot make a new Worker", sent.worker),
            STARTUP_FAILED => "Cloudflare loads the Worker to check an upload, and the code that runs as its modules are loaded (before any request) failed. Cloudflare names three causes: an error thrown there, more than 1 second of CPU time, and more than 128 MB of memory. Change what the Worker does when it is loaded, then deploy again".to_string(),
            TOO_LARGE => {
                let total: usize = sent.modules.iter().map(|(_, size)| size).sum();
                let largest = sent.modules.iter().max_by_key(|(_, size)| *size).map(|(name, size)| format!(", the largest {name} ({})", mib(*size))).unwrap_or_default();
                format!("the Worker is larger than Cloudflare takes (64 MiB uncompressed, on every plan; the public files do not count). The modules of this upload came to {}{largest}. Make the Worker's code smaller, then deploy again", mib(total))
            }
            BUSY => format!("Cloudflare was changing the Worker {} for another request at the same time (another deploy, or a change in the dashboard). Run the same command again once that has finished", sent.worker),
            TOO_MANY_WORKERS => format!("the account has as many Workers as its plan allows (100 on Workers Free, 500 on Workers Paid), so Cloudflare does not make the Worker {}. Delete a Worker the account no longer uses, then deploy again", sent.worker),
            VALUE_TOO_LARGE => {
                // The largest variable is a clue, not the answer: the code covers secrets as well, and the answer
                // that would name the value is not read. Only a variable over the limit is said to be the one
                let clue = match sent.vars.iter().max_by_key(|(_, size)| *size) {
                    Some((name, size)) if *size > KB5_HIGH => format!("The largest variable this upload sent, {name} ({size} bytes), is over 5 KB: make it smaller in cloudflare.rs (a value that is not a credential can go into KV, D1 or R2 instead), then deploy again"),
                    Some((name, size)) if *size > KB5_LOW => format!("The largest variable this upload sent, {name} ({size} bytes), is close to 5 KB and may be the one. Check the sizes of the Worker's variables and secrets, then deploy again"),
                    Some((name, size)) => format!("The largest variable this upload sent, {name} ({size} bytes), is under 5 KB, so the value over the limit is another. Check the sizes of the Worker's secrets, then deploy again"),
                    None => "This upload sent no text variable, so the value over the limit is another. Check the sizes of the Worker's secrets, then deploy again".to_string(),
                };
                format!("a variable or secret of the Worker is larger than Cloudflare takes (5 KB each). {clue}")
            }
            TOO_MANY_VALUES => format!(
                "the Worker would have more variables and secrets than Cloudflare takes (64 on Workers Free, 128 on Workers Paid, the two counted together). This upload sent {} text variables{}, and the Worker's secrets count too. Take out a variable in cloudflare.rs, or delete a secret the site no longer uses (in the Cloudflare dashboard), then deploy again",
                sent.vars.len(),
                if sent.secrets > 0 { format!(" and {} secret", sent.secrets) } else { String::new() }
            ),
            _ => continue,
        };
        lines.push(format!("code {code}: {line}"));
    }
    lines
}

/// How to make room for a secret on the Worker of a mode.
pub(crate) const ROOM_ON_WORKER: &str = "Delete a secret the site no longer uses (in the Cloudflare dashboard), or take out a variable in cloudflare.rs and deploy";

/// The explanations for the codes of a refused write of a secret (`hermet secret put`, `hermet session-key add`), one
/// line each. `of` is what has the secrets (`the Worker <name>`), `room` how to have fewer variables
/// and secrets there, and `again` the command to run again.
pub(crate) fn secret(codes: &[i64], of: &str, room: &str, again: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for code in unique(codes) {
        let line = match code {
            BUSY => format!("Cloudflare was changing {of} for another request at the same time (a deploy, or a change in the dashboard). Run {again} again once that has finished"),
            // Not KV, D1 or R2: what reads those is not what reads a Worker's secrets, so a credential put there can
            // be read by people and tools that have access to the data
            VALUE_TOO_LARGE => "the value is larger than Cloudflare takes for a secret (5 KB). Make it smaller; a credential that cannot be made smaller belongs in a secret manager suited to it, not in a store for the site's data".to_string(),
            TOO_MANY_VALUES => format!("{of} has as many variables and secrets as Cloudflare takes (64 on Workers Free, 128 on Workers Paid, the two counted together), so it takes no new one. {room}, then run {again} again"),
            _ => continue,
        };
        lines.push(format!("code {code}: {line}"));
    }
    lines
}

/// The codes in their order, each once.
fn unique(codes: &[i64]) -> Vec<i64> {
    let mut seen = Vec::new();
    for code in codes {
        if !seen.contains(code) {
            seen.push(*code);
        }
    }
    seen
}

/// A size in MiB with one decimal.
fn mib(bytes: usize) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent<'a>() -> Upload<'a> {
        Upload {
            worker: "my-site",
            modules: vec![
                ("index.js", 2 * 1024 * 1024),
                ("index_bg.wasm", 70 * 1024 * 1024),
            ],
            vars: vec![("GREETING".into(), 5), ("LARGE".into(), 6000)],
            secrets: 1,
        }
    }

    #[test]
    fn each_code_hermet_knows_is_explained() {
        let s = sent();
        assert!(upload(&[REFUSED], &s)[0].contains(
            "may not upload the Worker my-site. This takes the permission Workers Scripts: Edit"
        ));
        assert!(upload(&[STARTUP_FAILED], &s)[0]
            .starts_with("code 10021: Cloudflare loads the Worker to check an upload"));
        assert!(upload(&[TOO_LARGE], &s)[0].contains(
            "The modules of this upload came to 72.0 MiB, the largest index_bg.wasm (70.0 MiB)"
        ));
        assert!(
            upload(&[BUSY], &s)[0].contains("changing the Worker my-site")
                && upload(&[BUSY], &s)[0]
                    .ends_with("Run the same command again once that has finished")
        );
        assert!(upload(&[TOO_MANY_WORKERS], &s)[0].contains("does not make the Worker my-site"));
        assert!(upload(&[VALUE_TOO_LARGE], &s)[0].contains("The largest variable this upload sent, LARGE (6000 bytes), is over 5 KB: make it smaller in cloudflare.rs"));
        assert!(upload(&[TOO_MANY_VALUES], &s)[0].contains(
            "This upload sent 2 text variables and 1 secret, and the Worker's secrets count too"
        ));
        let none = Upload {
            worker: "w",
            modules: Vec::new(),
            vars: Vec::new(),
            secrets: 0,
        };
        // 10054 with no variable, with variables all under the limit, and with one close to it: the variables are a
        // clue, and nothing tells to make a variable smaller that is not over the limit
        let empty = &upload(&[VALUE_TOO_LARGE], &none)[0];
        assert!(empty.contains("This upload sent no text variable, so the value over the limit is another. Check the sizes of the Worker's secrets") && !empty.contains("cloudflare.rs"), "{empty}");
        let small = Upload {
            worker: "w",
            modules: Vec::new(),
            vars: vec![("A".into(), 12), ("B".into(), 5000)],
            secrets: 1,
        };
        let under = &upload(&[VALUE_TOO_LARGE], &small)[0];
        assert!(under.contains("The largest variable this upload sent, B (5000 bytes), is under 5 KB, so the value over the limit is another") && !under.contains("make it smaller"), "{under}");
        let near = Upload {
            worker: "w",
            modules: Vec::new(),
            vars: vec![("C".into(), 5100)],
            secrets: 0,
        };
        let close = &upload(&[VALUE_TOO_LARGE], &near)[0];
        assert!(close.contains("C (5100 bytes), is close to 5 KB and may be the one. Check the sizes of the Worker's variables and secrets") && !close.contains("make it smaller"), "{close}");
        let over = Upload {
            worker: "w",
            modules: Vec::new(),
            vars: vec![("D".into(), 5121)],
            secrets: 0,
        };
        assert!(upload(&[VALUE_TOO_LARGE], &over)[0]
            .contains("D (5121 bytes), is over 5 KB: make it smaller"));
        // No line names KV, D1 or R2 for a secret: only for a variable over the limit, and not for a credential
        for line in [empty, under, close].into_iter().chain(&secret(
            &[VALUE_TOO_LARGE],
            "the Worker w",
            "deploy",
            "x",
        )) {
            assert!(!line.contains("KV, D1 or R2"), "{line}");
        }
        assert!(
            upload(&[TOO_MANY_VALUES], &none)[0].contains("This upload sent 0 text variables, and")
        );
        assert!(
            secret(&[BUSY], "the Worker w", ROOM_ON_WORKER, "hermet secret put")
                .iter()
                .any(|l| l.ends_with("Run hermet secret put again once that has finished"))
        );
        assert!(
            secret(&[VALUE_TOO_LARGE], "the Worker w", ROOM_ON_WORKER, "x")[0]
                .starts_with("code 10054: the value is larger")
                && secret(&[VALUE_TOO_LARGE], "the Worker w", ROOM_ON_WORKER, "x")[0]
                    .contains("secret manager")
        );
        assert!(
            secret(&[TOO_MANY_VALUES], "the Worker w", ROOM_ON_WORKER, "x")[0]
                .contains("the Worker w has as many variables and secrets")
        );
    }

    #[test]
    fn other_codes_and_repeats() {
        let s = sent();
        // Codes Hermet does not explain: nothing; a code that comes twice: once; several: in their order
        assert!(upload(&[10013, 100402], &s).is_empty());
        assert!(secret(
            &[STARTUP_FAILED, TOO_LARGE, 10007],
            "the Worker w",
            "deploy",
            "x"
        )
        .is_empty());
        assert_eq!(upload(&[BUSY, BUSY], &s).len(), 1);
        let both = upload(&[TOO_MANY_VALUES, 9999, VALUE_TOO_LARGE], &s);
        assert!(
            both.len() == 2
                && both[0].starts_with("code 10055")
                && both[1].starts_with("code 10054"),
            "{both:?}"
        );
    }
}
