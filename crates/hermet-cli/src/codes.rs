//! Hermet's own words for the error codes of Cloudflare's API whose cause and fix it knows (Issue #325).
//!
//! What a code means is taken from Cloudflare's documentation ("Errors", Errors on Worker upload, and "Limits"; read
//! on 2026-12-14). A code is explained only where that meaning names one cause and the change that removes it; the
//! others are left to the status, the code and, where it may be shown, Cloudflare's message.
//!
//! An explanation is chosen by the numeric code alone, and the facts it adds are what Hermet sent (the sizes of the
//! modules, the names and sizes of the text variables of `cloudflare.rs`), never text of the answer and never the value
//! of a secret. So it is shown also for a request that carried a secret, whose answer is not shown at all.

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
            STARTUP_FAILED => "Cloudflare loads the Worker to check an upload, and the code that runs as its modules are loaded (before any request) failed. Cloudflare names three causes: an error thrown there, more than 1 second of CPU time, and more than 128 MB of memory. Change what the Worker does when it is loaded, then deploy again".to_string(),
            TOO_LARGE => {
                let total: usize = sent.modules.iter().map(|(_, size)| size).sum();
                let largest = sent.modules.iter().max_by_key(|(_, size)| *size).map(|(name, size)| format!(", the largest {name} ({})", mib(*size))).unwrap_or_default();
                format!("the Worker is larger than Cloudflare takes (64 MiB uncompressed, on every plan; the public files do not count). The modules of this upload came to {}{largest}. Make the Worker's code smaller, then deploy again", mib(total))
            }
            BUSY => format!("Cloudflare was changing the Worker {} for another request at the same time (another deploy, or a change in the dashboard). Run the same command again once that has finished", sent.worker),
            TOO_MANY_WORKERS => format!("the account has as many Workers as its plan allows (100 on Workers Free, 500 on Workers Paid), so Cloudflare does not make the Worker {}. Delete a Worker the account no longer uses, then deploy again", sent.worker),
            VALUE_TOO_LARGE => {
                let largest = match sent.vars.iter().max_by_key(|(_, size)| *size) {
                    Some((name, size)) => format!(" The largest variable this upload sent is {name} ({size} bytes)."),
                    None => " This upload sent no text variable.".to_string(),
                };
                format!("a variable or secret of the Worker is larger than Cloudflare takes (5 KB each).{largest} Make it smaller in cloudflare.rs (a large value can go into KV, D1 or R2 instead), then deploy again")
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

/// The explanations for the codes of a refused write of a secret (`hermet secret put`, `hermet session-key add`), one
/// line each. `again` is the command to run again.
pub(crate) fn secret(codes: &[i64], worker: &str, again: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for code in unique(codes) {
        let line = match code {
            BUSY => format!("Cloudflare was changing the Worker {worker} for another request at the same time (a deploy, or a change in the dashboard). Run {again} again once that has finished"),
            VALUE_TOO_LARGE => "the value is larger than Cloudflare takes for a secret (5 KB). A large value can go into KV, D1 or R2 instead".to_string(),
            TOO_MANY_VALUES => format!("the Worker {worker} has as many variables and secrets as Cloudflare takes (64 on Workers Free, 128 on Workers Paid, the two counted together), so it takes no new one. Delete a secret the site no longer uses (in the Cloudflare dashboard), or take out a variable in cloudflare.rs and deploy, then run {again} again"),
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
        Upload { worker: "my-site", modules: vec![("index.js", 2 * 1024 * 1024), ("index_bg.wasm", 70 * 1024 * 1024)], vars: vec![("GREETING".into(), 5), ("LARGE".into(), 6000)], secrets: 1 }
    }

    #[test]
    fn each_code_hermet_knows_is_explained() {
        let s = sent();
        assert!(upload(&[STARTUP_FAILED], &s)[0].starts_with("code 10021: Cloudflare loads the Worker to check an upload"));
        assert!(upload(&[TOO_LARGE], &s)[0].contains("The modules of this upload came to 72.0 MiB, the largest index_bg.wasm (70.0 MiB)"));
        assert!(upload(&[BUSY], &s)[0].contains("changing the Worker my-site") && upload(&[BUSY], &s)[0].ends_with("Run the same command again once that has finished"));
        assert!(upload(&[TOO_MANY_WORKERS], &s)[0].contains("does not make the Worker my-site"));
        assert!(upload(&[VALUE_TOO_LARGE], &s)[0].contains("The largest variable this upload sent is LARGE (6000 bytes)."));
        assert!(upload(&[TOO_MANY_VALUES], &s)[0].contains("This upload sent 2 text variables and 1 secret, and the Worker's secrets count too"));
        let none = Upload { worker: "w", modules: Vec::new(), vars: Vec::new(), secrets: 0 };
        assert!(upload(&[VALUE_TOO_LARGE], &none)[0].contains("This upload sent no text variable."));
        assert!(upload(&[TOO_MANY_VALUES], &none)[0].contains("This upload sent 0 text variables, and"));
        assert!(secret(&[BUSY], "w", "hermet secret put").iter().any(|l| l.ends_with("Run hermet secret put again once that has finished")));
        assert!(secret(&[VALUE_TOO_LARGE], "w", "x")[0].starts_with("code 10054: the value is larger"));
        assert!(secret(&[TOO_MANY_VALUES], "w", "x")[0].contains("the Worker w has as many variables and secrets"));
    }

    #[test]
    fn other_codes_and_repeats() {
        let s = sent();
        // Codes Hermet does not explain: nothing; a code that comes twice: once; several: in their order
        assert!(upload(&[10013, 10000, 100402], &s).is_empty());
        assert!(secret(&[STARTUP_FAILED, TOO_LARGE, 10007], "w", "x").is_empty());
        assert_eq!(upload(&[BUSY, BUSY], &s).len(), 1);
        let both = upload(&[TOO_MANY_VALUES, 9999, VALUE_TOO_LARGE], &s);
        assert!(both.len() == 2 && both[0].starts_with("code 10055") && both[1].starts_with("code 10054"), "{both:?}");
    }
}
