//! Uploading public files (`[assets]`). Same steps as `syncAssets` in Wrangler 4.172.1 (the pinned version CI/CD uses) (2026-11-22):
//!
//! 1. Build the list of files in the public directory (manifest): path starting with `/` -> { hash, size }.
//!    The hash is the first 32 hex digits of the BLAKE3 of the content's base64 joined with the extension (without `.`).
//!    `_headers`, `_redirects`, and `.assetsignore` are not sent (the contents of `_headers` and `_redirects` go into the Worker metadata)
//! 2. Send the list to `POST /workers/scripts/<name>/assets-upload-session`. The response holds an upload JWT and
//!    the hashes of the files Cloudflare does not have yet, in batches (buckets)
//! 3. Send each batch with `POST /workers/assets/upload?base64=true` (authenticated with the JWT from step 2, not the account token).
//!    Each multipart part's name and file name are the hash, the content is base64, and the type comes from the extension (same table as Wrangler).
//!    If the JWT from step 2 carries `wrangler_single_asset_uploads`, send files one at a time, raw, with `POST /workers/assets/upload/<hash>`
//! 4. Put the JWT from the last response (the completion token) into `assets.jwt` in the Worker upload metadata.
//!    If there is nothing to send (Cloudflare has every file), the JWT from step 2 is the completion token as is
//!
//! If any step fails, no completion token is returned (the caller does not publish the Worker). Wrangler retries a failed batch up to 5 times;
//! this code does not retry (running the same command again sends only the files Cloudflare does not have).

use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

use crate::{
    access,
    api::{Api, Body},
    json::Json,
};

/// Size limit for a single file (25 MiB, same as Wrangler)
const MAX_ASSET_SIZE: u64 = 25 * 1024 * 1024;
/// Maximum number of asset groups uploaded in parallel.
const MAX_UPLOAD_CONCURRENCY: usize = 4;
/// Maximum number of worker threads used when hashing public files for the manifest.
const MAX_HASH_CONCURRENCY: usize = 8;
/// Raw bytes read per chunk when streaming a file into base64 + BLAKE3 (must be a multiple of 3).
const HASH_CHUNK_BYTES: usize = 48 * 1024;
/// Base64 bytes produced for a full `HASH_CHUNK_BYTES` chunk.
const HASH_B64_BYTES: usize = (HASH_CHUNK_BYTES / 3) * 4;
/// Files not sent (directly under the public directory)
const META_FILES: [&str; 3] = ["_headers", "_redirects", ".assetsignore"];

/// One manifest entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Path starting with `/` (`/assets/x.js`)
    pub(crate) path: String,
    pub(crate) hash: String,
    pub(crate) size: u64,
}

/// Base64-encodes `contents` once and computes the Wrangler-compatible hash (first 32 hex digits of BLAKE3 of the base64 joined with `extension`).
fn base64_and_hash(contents: &[u8], extension: &str) -> (String, String) {
    let encoded = hermet_syntax::base64(contents);
    let mut hasher = blake3::Hasher::new();
    hasher.update(encoded.as_bytes());
    hasher.update(extension.as_bytes());
    let digest = hasher.finalize().to_hex()[..32].to_string();
    (encoded, digest)
}

/// Same hash as Wrangler: the first 32 hex digits of the BLAKE3 of the content's base64 joined with the extension (without `.`; empty if none).
pub(crate) fn hash(contents: &[u8], extension: &str) -> String {
    base64_and_hash(contents, extension).1
}

/// Encodes `input` as standard base64 into `out` and returns the number of bytes written.
/// `out` must be at least `input.len().div_ceil(3) * 4` bytes long.
fn encode_base64_chunk(input: &[u8], out: &mut [u8]) -> usize {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut pos = 0;
    let (chunks, rem) = input.as_chunks::<3>();
    for &[b0, b1, b2] in chunks {
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out[pos] = T[((n >> 18) & 63) as usize];
        out[pos + 1] = T[((n >> 12) & 63) as usize];
        out[pos + 2] = T[((n >> 6) & 63) as usize];
        out[pos + 3] = T[(n & 63) as usize];
        pos += 4;
    }
    if !rem.is_empty() {
        let b0 = rem[0] as u32;
        let b1 = if rem.len() > 1 { rem[1] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8);
        out[pos] = T[((n >> 18) & 63) as usize];
        out[pos + 1] = T[((n >> 12) & 63) as usize];
        out[pos + 2] = if rem.len() > 1 {
            T[((n >> 6) & 63) as usize]
        } else {
            b'='
        };
        out[pos + 3] = b'=';
        pos += 4;
    }
    pos
}

/// Streams bytes from `reader` in fixed 3-byte-aligned chunks, base64-encodes each chunk into `b64_buf`,
/// feeds the encoded bytes into `blake3::Hasher`, and appends `extension` before finalizing the first 32 hex digits.
fn hash_reader<R: Read>(
    mut reader: R,
    extension: &str,
    raw_buf: &mut [u8],
    b64_buf: &mut [u8],
) -> io::Result<String> {
    debug_assert!(!raw_buf.is_empty() && raw_buf.len().is_multiple_of(3));
    debug_assert!(b64_buf.len() >= (raw_buf.len() / 3) * 4);

    let mut hasher = blake3::Hasher::new();
    let mut carry = 0usize;
    loop {
        let n = match reader.read(&mut raw_buf[carry..]) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            if carry > 0 {
                let encoded_len = encode_base64_chunk(&raw_buf[..carry], b64_buf);
                hasher.update(&b64_buf[..encoded_len]);
            }
            break;
        }
        let total = carry + n;
        let full = total - (total % 3);
        if full > 0 {
            let encoded_len = encode_base64_chunk(&raw_buf[..full], b64_buf);
            hasher.update(&b64_buf[..encoded_len]);
        }
        let rem = total - full;
        if rem > 0 {
            raw_buf.copy_within(full..total, 0);
        }
        carry = rem;
    }
    hasher.update(extension.as_bytes());
    Ok(hasher.finalize().to_hex()[..32].to_string())
}

/// Computes the Wrangler-compatible hash for the file at `path` using fixed caller-supplied buffers.
fn hash_file(
    path: &Path,
    extension: &str,
    raw_buf: &mut [u8],
    b64_buf: &mut [u8],
) -> io::Result<String> {
    let file = fs::File::open(path)?;
    hash_reader(file, extension, raw_buf, b64_buf)
}

/// File type, looked up by extension in the same table as Wrangler (`mime_table.rs`, generated from the mime table bundled in the pinned Wrangler).
/// text/ types get a charset (same as Wrangler's getContentType).
/// Unknown extensions and files without an extension give `None` (sent as `application/null`, as Wrangler does; Cloudflare then serves them
/// without a Content-Type).
pub(crate) fn content_type(path: &str) -> Option<String> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    let at = crate::mime_table::MIME_TABLE
        .binary_search_by(|(e, _)| (*e).cmp(ext.as_str()))
        .ok()?;
    let t = crate::mime_table::MIME_TABLE[at].1;
    Some(if t.starts_with("text/") && !t.contains("charset") {
        format!("{t}; charset=utf-8")
    } else {
        t.to_string()
    })
}

struct PendingAsset {
    full_path: PathBuf,
    rel: String,
    size: u64,
}

/// The list of files in the public directory (in path order). `.assetsignore` is not supported yet (stops if present).
/// Stops if a Pages `_worker.js` (file or folder) is at the top level (same as Wrangler's errorOnLegacyPagesWorkerJSAsset,
/// because it would serve server-side code as a public file. Wrangler allows it with .assetsignore; that is not supported here).
pub(crate) fn manifest(dir: &Path) -> Result<Vec<Entry>, String> {
    if !dir.is_dir() {
        return Err(format!(
            "the public directory {} does not exist ([assets] directory; the build writes it)",
            dir.display()
        ));
    }
    if dir.join(".assetsignore").exists() {
        return Err(format!(
            "{} contains .assetsignore. hermet deploy does not support .assetsignore yet",
            dir.display()
        ));
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    let max_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(MAX_HASH_CONCURRENCY);
    let mut out = hash_pending_files(&files, max_workers, |file, raw_buf, b64_buf| {
        let ext = file
            .full_path
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("");
        hash_file(&file.full_path, ext, raw_buf, b64_buf)
            .map_err(|e| format!("cannot read {}: {e}", file.rel))
    })?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<PendingAsset>) -> Result<(), String> {
    for e in fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let path = e.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if meta.file_type().is_symlink() {
            return Err(format!("{rel} is a symbolic link (not allowed)"));
        }
        // Same test as Wrangler: the path relative to the public directory starts with _worker.js (a file named _worker.js, or anything under _worker.js/)
        if rel.starts_with("_worker.js") {
            return Err(format!(
                "the public directory contains {rel}. A Pages _worker.js is server-side code; uploading it as a public file would make it downloadable from browsers, so the deploy stops. Remove it from the public directory (Wrangler stops in the same case)"
            ));
        }
        if meta.is_dir() {
            walk(root, &path, out)?;
            continue;
        }
        if META_FILES.contains(&rel.as_str()) {
            continue;
        }
        if meta.len() > MAX_ASSET_SIZE {
            return Err(format!(
                "{rel} is {} bytes. A public file can be at most 25 MiB",
                meta.len()
            ));
        }
        out.push(PendingAsset {
            full_path: path,
            rel,
            size: meta.len(),
        });
    }
    Ok(())
}

fn hash_pending_files<F>(
    files: &[PendingAsset],
    max_workers: usize,
    hash_one: F,
) -> Result<Vec<Entry>, String>
where
    F: Fn(&PendingAsset, &mut [u8], &mut [u8]) -> Result<String, String> + Sync,
{
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let workers = files.len().min(max_workers);
    if files.len() == 1 || workers <= 1 {
        let mut raw_buf = vec![0u8; HASH_CHUNK_BYTES];
        let mut b64_buf = vec![0u8; HASH_B64_BYTES];
        let mut out = Vec::with_capacity(files.len());
        for file in files {
            let digest = hash_one(file, &mut raw_buf, &mut b64_buf)?;
            out.push(Entry {
                path: format!("/{}", file.rel),
                hash: digest,
                size: file.size,
            });
        }
        return Ok(out);
    }

    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first_err: Mutex<Option<String>> = Mutex::new(None);
    let entries: Mutex<Vec<Entry>> = Mutex::new(Vec::with_capacity(files.len()));

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let mut raw_buf = vec![0u8; HASH_CHUNK_BYTES];
                let mut b64_buf = vec![0u8; HASH_B64_BYTES];
                let mut local = Vec::new();
                loop {
                    if failed.load(Ordering::Acquire) {
                        break;
                    }
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(idx) else {
                        break;
                    };
                    match hash_one(file, &mut raw_buf, &mut b64_buf) {
                        Ok(digest) => {
                            local.push(Entry {
                                path: format!("/{}", file.rel),
                                hash: digest,
                                size: file.size,
                            });
                        }
                        Err(err) => {
                            failed.store(true, Ordering::Release);
                            let mut slot = first_err.lock().unwrap();
                            if slot.is_none() {
                                *slot = Some(err);
                            }
                            break;
                        }
                    }
                }
                if !local.is_empty() && !failed.load(Ordering::Acquire) {
                    entries.lock().unwrap().extend(local);
                }
            });
        }
    });

    if let Some(err) = first_err.into_inner().unwrap() {
        return Err(err);
    }
    Ok(entries.into_inner().unwrap())
}

/// Turns the list into the body of the upload-session API call: `{"manifest":{"/path":{"hash":"…","size":n}}}`.
pub(crate) fn manifest_json(entries: &[Entry]) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|e| {
            format!(
                "{}:{{\"hash\":{},\"size\":{}}}",
                json(&e.path),
                json(&e.hash),
                e.size
            )
        })
        .collect();
    format!("{{\"manifest\":{{{}}}}}", items.join(","))
}

fn json(s: &str) -> String {
    hermet_build::diag::json_string(s)
}

/// Result of an upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Uploaded {
    /// Completion token (`assets.jwt` in the Worker upload metadata)
    pub(crate) jwt: String,
    /// Number of files sent (files Cloudflare already had are not sent)
    pub(crate) sent: usize,
    /// How they were sent (only when something was sent)
    pub(crate) mode: Option<Mode>,
    /// Number of requests sent (batches for multipart, files for one at a time)
    pub(crate) requests: usize,
}

/// How files are sent. Cloudflare decides, through the upload-session JWT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// multipart per batch (content as base64): `POST /workers/assets/upload?base64=true`
    Multipart,
    /// One at a time, raw: `POST /workers/assets/upload/<hash>`
    Single,
}

impl Mode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Mode::Multipart => "multipart (per bucket, base64)",
            Mode::Single => "one at a time (raw)",
        }
    }
}

/// Uploads the files in the public directory `dir` for Worker `name`. On success, returns the completion token.
pub(crate) fn upload(
    api: &Api,
    name: &str,
    dir: &Path,
    entries: &[Entry],
) -> Result<Uploaded, String> {
    let reply = api.call(
        "POST",
        &format!("/workers/scripts/{name}/assets-upload-session"),
        &[],
        Body::Json(&manifest_json(entries)),
    )?;
    if !reply.ok() {
        return Err(format!(
            "cannot start the upload: {}",
            access::described(&reply, access::WORKERS_EDIT)
        ));
    }
    let result = reply
        .result()
        .ok_or("the upload session response has no result")?;
    let jwt = result
        .get("jwt")
        .and_then(Json::str)
        .filter(|j| !j.is_empty())
        .ok_or("the upload session response has no jwt")?
        .to_string();
    let mut by_hash: HashMap<&str, &Entry> = HashMap::with_capacity(entries.len());
    for e in entries {
        by_hash.entry(e.hash.as_str()).or_insert(e);
    }
    let mut buckets: Vec<Vec<&Entry>> = Vec::new();
    for bucket in result.get("buckets").map(Json::list).unwrap_or_default() {
        let mut files = Vec::new();
        for h in bucket.list() {
            let h = h.str().ok_or("a hash in buckets is not a string")?;
            files.push(*by_hash.get(h).ok_or_else(|| {
                format!("the server asked for a hash that is not in the manifest ({h})")
            })?);
        }
        if !files.is_empty() {
            buckets.push(files);
        }
    }
    // Nothing to send: the upload-session JWT is the completion token as is
    if buckets.is_empty() {
        return Ok(Uploaded {
            jwt,
            sent: 0,
            mode: None,
            requests: 0,
        });
    }
    let single = single_asset_uploads(&jwt);
    let groups: Vec<Vec<&Entry>> = if single {
        buckets.into_iter().flatten().map(|e| vec![e]).collect()
    } else {
        buckets
    };
    let mode = Some(if single {
        Mode::Single
    } else {
        Mode::Multipart
    });

    if groups.len() == 1 {
        let (sent, completion) = upload_group(api, &jwt, dir, single, &groups[0])?;
        let jwt = completion.ok_or("no completion token (jwt) was returned for the upload")?;
        return Ok(Uploaded {
            jwt,
            sent,
            mode,
            requests: 1,
        });
    }

    let workers = groups.len().min(MAX_UPLOAD_CONCURRENCY);
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first_err: Mutex<Option<String>> = Mutex::new(None);
    let completion: Mutex<Option<String>> = Mutex::new(None);
    let sent = AtomicUsize::new(0);
    let requests = AtomicUsize::new(0);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                if failed.load(Ordering::Acquire) {
                    break;
                }
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some(files) = groups.get(idx) else {
                    break;
                };
                match upload_group(api, &jwt, dir, single, files) {
                    Ok((count, token)) => {
                        sent.fetch_add(count, Ordering::Relaxed);
                        requests.fetch_add(1, Ordering::Relaxed);
                        if let Some(t) = token {
                            *completion.lock().unwrap() = Some(t);
                        }
                    }
                    Err(err) => {
                        failed.store(true, Ordering::Release);
                        let mut slot = first_err.lock().unwrap();
                        if slot.is_none() {
                            *slot = Some(err);
                        }
                        break;
                    }
                }
            });
        }
    });

    if let Some(err) = first_err.into_inner().unwrap() {
        return Err(err);
    }
    let jwt = completion
        .into_inner()
        .unwrap()
        .ok_or("no completion token (jwt) was returned for the upload")?;
    Ok(Uploaded {
        jwt,
        sent: sent.load(Ordering::Relaxed),
        mode,
        requests: requests.load(Ordering::Relaxed),
    })
}

/// Uploads one group (a single file in `Mode::Single`, or a bucket in `Mode::Multipart`).
/// Re-reads each file from disk and verifies its hash before sending so mid-deploy file swaps are never uploaded.
fn upload_group(
    api: &Api,
    jwt: &str,
    dir: &Path,
    single: bool,
    files: &[&Entry],
) -> Result<(usize, Option<String>), String> {
    let reply = if single {
        let e = files[0];
        let file = dir.join(e.path.trim_start_matches('/'));
        let bytes = fs::read(&file).map_err(|err| format!("cannot read {}: {err}", e.path))?;
        let ext = file.extension().and_then(|x| x.to_str()).unwrap_or("");
        if hash(&bytes, ext) != e.hash {
            return Err(format!("{} changed after it was checked (is another build of this site running?). It was not sent", e.path));
        }
        let kind = content_type(&e.path).unwrap_or_else(|| "application/null".to_string());
        api.call_as(
            jwt,
            "POST",
            &format!("/workers/assets/upload/{}", e.hash),
            &[],
            Body::Bytes {
                bytes,
                content_type: &kind,
            },
        )?
    } else {
        let mut parts = Vec::with_capacity(files.len());
        for e in files {
            let file = dir.join(e.path.trim_start_matches('/'));
            let bytes = fs::read(&file).map_err(|err| format!("cannot read {}: {err}", e.path))?;
            let ext = file.extension().and_then(|x| x.to_str()).unwrap_or("");
            let (encoded, digest) = base64_and_hash(&bytes, ext);
            if digest != e.hash {
                return Err(format!("{} changed after it was checked (is another build of this site running?). It was not sent", e.path));
            }
            parts.push((
                e.hash.clone(),
                encoded,
                content_type(&e.path).unwrap_or_else(|| "application/null".to_string()),
            ));
        }
        api.call_as(
            jwt,
            "POST",
            "/workers/assets/upload?base64=true",
            &[],
            Body::Assets(&parts),
        )?
    };
    if !reply.ok() {
        let names: Vec<&str> = files.iter().map(|e| e.path.as_str()).collect();
        return Err(format!(
            "failed to upload {}: {}",
            names.join(", "),
            reply.describe()
        ));
    }
    let token = reply
        .result()
        .and_then(|r| r.get("jwt"))
        .and_then(Json::str)
        .filter(|j| !j.is_empty())
        .map(str::to_string);
    Ok((files.len(), token))
}

/// Whether the upload-session JWT payload has `wrangler_single_asset_uploads: true` (Cloudflare's signal to send files one at a time; same as Wrangler).
fn single_asset_uploads(jwt: &str) -> bool {
    let Some(payload) = jwt.split('.').nth(1) else {
        return false;
    };
    let Some(bytes) = base64url_decode(payload) else {
        return false;
    };
    let Some(json) = std::str::from_utf8(&bytes).ok().and_then(Json::parse) else {
        return false;
    };
    json.get("wrangler_single_asset_uploads") == Some(&Json::Bool(true))
}

fn base64url_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for &c in s.trim_end_matches('=').as_bytes() {
        buf = (buf << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives the same value as Wrangler 4.162.0's hashFile (expected values computed the same way with blake3-wasm from examples/guide/node_modules)
    #[test]
    fn hash_matches_wrangler() {
        assert_eq!(hash(b"hello", "txt"), WRANGLER_HELLO_TXT);
        assert_eq!(hash(b"", ""), WRANGLER_EMPTY);
        assert_eq!(hash("<p>こんにちは</p>".as_bytes(), "html"), WRANGLER_HTML);
    }
    const WRANGLER_HELLO_TXT: &str = "f0b3413d4cabb000327fad369003d6a5";
    const WRANGLER_EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc949";
    const WRANGLER_HTML: &str = "e67ca8a06069f295d1681afef5c2ad18";

    #[test]
    fn content_types_like_wrangler() {
        for (p, t) in [
            ("/a.html", Some("text/html; charset=utf-8")),
            ("/assets/x.0123.js", Some("text/javascript; charset=utf-8")),
            ("/manifest.webmanifest", Some("application/manifest+json")),
            ("/favicon.svg", Some("image/svg+xml")),
            ("/i.ICO", Some("image/vnd.microsoft.icon")),
            ("/f.woff2", Some("font/woff2")),
            ("/README", None),
            ("/x.unknown", None),
        ] {
            assert_eq!(content_type(p).as_deref(), t, "{p}");
        }
        // Review (2026-11-22): types Wrangler knows must match too, even for files Hermet does not write itself (files the site's build puts there).
        // Pair .vtt captions with an extension nobody knows
        assert_eq!(
            content_type("/captions/ja.vtt").as_deref(),
            Some("text/vtt; charset=utf-8")
        );
        assert_eq!(content_type("/captions/ja.hermet-unknown-ext"), None);
        for (p, t) in [
            ("/a.md", "text/markdown; charset=utf-8"),
            ("/a.mp3", "audio/mpeg"),
            ("/a.pdf", "application/pdf"),
            ("/a.xml", "application/xml"),
            ("/a.txt", "text/plain; charset=utf-8"),
            ("/a.tar.gz", "application/gzip"),
        ] {
            assert_eq!(content_type(p).as_deref(), Some(t), "{p}");
        }
        // Files without an extension, and files that are just a leading ".", have no type (same as mime's getType)
        assert_eq!(
            (
                content_type("/LICENSE"),
                content_type("/.well-known/.hidden")
            ),
            (None, None)
        );
        // The table is sorted by extension for binary search, with no duplicates
        assert!(crate::mime_table::MIME_TABLE
            .windows(2)
            .all(|w| w[0].0 < w[1].0));
    }

    /// Review (2026-11-22): a Pages _worker.js (file or folder) stops the build of the list
    #[test]
    fn refuses_pages_worker_js() {
        let d = std::env::temp_dir().join(format!("hermet-assets-workerjs-{}", std::process::id()));
        for make in [0, 1] {
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("assets")).unwrap();
            fs::write(d.join("assets/x.js"), "x").unwrap();
            if make == 0 {
                fs::write(d.join("_worker.js"), "export default {}").unwrap();
            } else {
                fs::create_dir_all(d.join("_worker.js")).unwrap();
                fs::write(d.join("_worker.js/index.js"), "export default {}").unwrap();
            }
            let e = manifest(&d).unwrap_err();
            assert!(
                e.contains("_worker.js") && e.contains("server-side code"),
                "{e}"
            );
        }
        // Not at the top level: an ordinary file (Wrangler also looks only at the top level)
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("assets")).unwrap();
        fs::write(d.join("assets/_worker.js"), "x").unwrap();
        assert_eq!(manifest(&d).unwrap().len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn manifest_skips_meta_files() {
        let d = std::env::temp_dir().join(format!("hermet-assets-manifest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("assets")).unwrap();
        fs::write(d.join("_headers"), "/*\n  X: y\n").unwrap();
        fs::write(d.join("_redirects"), "").unwrap();
        fs::write(d.join("assets/x.js"), "x").unwrap();
        fs::write(d.join("index.html"), "<p>a</p>").unwrap();
        let m = manifest(&d).unwrap();
        assert_eq!(
            m.iter()
                .map(|e| (e.path.as_str(), e.size))
                .collect::<Vec<_>>(),
            [("/assets/x.js", 1), ("/index.html", 8)]
        );
        assert_eq!(m[0].hash, hash(b"x", "js"));
        assert_eq!(
            manifest_json(&m[..1]),
            format!(
                "{{\"manifest\":{{\"/assets/x.js\":{{\"hash\":\"{}\",\"size\":1}}}}}}",
                m[0].hash
            )
        );
        fs::write(d.join(".assetsignore"), "x").unwrap();
        assert!(manifest(&d).unwrap_err().contains(".assetsignore"));
        let _ = fs::remove_dir_all(&d);
        assert!(manifest(&d).unwrap_err().contains("does not exist"));
    }

    #[test]
    fn reads_the_single_upload_mark() {
        let jwt = |payload: &str| {
            format!(
                "h.{}.s",
                hermet_syntax::base64(payload.as_bytes())
                    .replace('+', "-")
                    .replace('/', "_")
                    .trim_end_matches('=')
            )
        };
        assert!(single_asset_uploads(&jwt(
            r#"{"wrangler_single_asset_uploads":true}"#
        )));
        assert!(!single_asset_uploads(&jwt(
            r#"{"wrangler_single_asset_uploads":false}"#
        )));
        assert!(
            !single_asset_uploads(&jwt("{}"))
                && !single_asset_uploads("x")
                && !single_asset_uploads("a.!!.b")
        );
    }

    #[test]
    fn base64_and_hash_matches_hash_and_base64() {
        for (bytes, ext) in [
            (b"hello".as_slice(), "txt"),
            (b"".as_slice(), ""),
            ("<p>こんにちは</p>".as_bytes(), "html"),
        ] {
            let (b64, digest) = base64_and_hash(bytes, ext);
            assert_eq!(b64, hermet_syntax::base64(bytes));
            assert_eq!(digest, hash(bytes, ext));
        }
    }

    struct TestReq {
        method: String,
        path: String,
        auth: Option<String>,
        content_type: Option<String>,
        body: Vec<u8>,
    }

    struct MockServer {
        base: String,
        addr: std::net::SocketAddr,
        stop: std::sync::Arc<AtomicBool>,
        accept_thread: Option<std::thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start<F>(handler: F) -> Self
        where
            F: Fn(TestReq) -> (u16, String) + Send + Sync + 'static,
        {
            use std::io::Write;
            use std::net::TcpListener;
            use std::sync::Arc;

            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock listener");
            let addr = listener.local_addr().unwrap();
            let base = format!("http://127.0.0.1:{}", addr.port());
            let stop = Arc::new(AtomicBool::new(false));
            let stop_srv = Arc::clone(&stop);
            let handler = Arc::new(handler);

            let accept_thread = std::thread::spawn(move || {
                let mut workers = Vec::new();
                while let Ok((mut stream, _)) = listener.accept() {
                    if stop_srv.load(Ordering::Acquire) {
                        break;
                    }
                    let h = Arc::clone(&handler);
                    workers.push(std::thread::spawn(move || {
                        let Some(req) = read_http_request(&mut stream) else {
                            return;
                        };
                        let (status, body) = h(req);
                        let resp = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }));
                }
                for w in workers {
                    let _ = w.join();
                }
            });

            Self {
                base,
                addr,
                stop,
                accept_thread: Some(accept_thread),
            }
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let _ = std::net::TcpStream::connect(self.addr);
            if let Some(t) = self.accept_thread.take() {
                let _ = t.join();
            }
        }
    }

    fn read_http_request(stream: &mut std::net::TcpStream) -> Option<TestReq> {
        use std::io::Read;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let head_end = loop {
            let n = stream.read(&mut chunk).ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break p;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let mut first = head.split("\r\n").next()?.split(' ');
        let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
        let header = |name: &str| {
            head.split("\r\n").find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.trim().to_string())
            })
        };
        let auth = header("authorization");
        let content_type = header("content-type");
        let mut body = buf[head_end + 4..].to_vec();
        if let Some(len) = header("content-length").and_then(|l| l.parse::<usize>().ok()) {
            while body.len() < len {
                let n = stream.read(&mut chunk).ok()?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..n]);
            }
        } else if header("transfer-encoding")
            .is_some_and(|t| t.to_ascii_lowercase().contains("chunked"))
        {
            while !body.ends_with(b"0\r\n\r\n") {
                let n = stream.read(&mut chunk).ok()?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..n]);
            }
        }
        Some(TestReq {
            method,
            path,
            auth,
            content_type,
            body,
        })
    }

    fn temp_public_dir(label: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hermet-assets-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (rel, content) in files {
            let p = dir.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(p, content).unwrap();
        }
        dir
    }

    #[test]
    fn upload_multipart_runs_with_bounded_concurrency_and_parallel_speedup() {
        use std::sync::Arc;

        const GROUPS: usize = 8;
        let files: Vec<(String, Vec<u8>)> = (0..GROUPS)
            .map(|i| {
                (
                    format!("f{i}.js"),
                    format!("console.log({i});").into_bytes(),
                )
            })
            .collect();
        let file_refs: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        let dir = temp_public_dir("parallel-multipart", &file_refs);
        let entries = manifest(&dir).unwrap();
        let buckets_json = entries
            .iter()
            .map(|e| format!("[\"{}\"]", e.hash))
            .collect::<Vec<_>>()
            .join(",");

        // The uploads are answered once MAX_UPLOAD_CONCURRENCY of them are in flight at the same time
        let overlap = Arc::new(crate::overlap::Overlap::new(MAX_UPLOAD_CONCURRENCY));
        let uploaded_count = Arc::new(AtomicUsize::new(0));
        let bodies = Arc::new(Mutex::new(Vec::<String>::new()));

        let overlap_srv = Arc::clone(&overlap);
        let uploaded_srv = Arc::clone(&uploaded_count);
        let bodies_srv = Arc::clone(&bodies);

        let server = MockServer::start(move |req| {
            assert_eq!(req.method, "POST");
            if req.path.ends_with("/assets-upload-session") {
                return (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":{{"jwt":"h.e30.s","buckets":[{buckets_json}]}}}}"#
                    ),
                );
            }
            assert_eq!(req.path, "/accounts/acc/workers/assets/upload?base64=true");
            assert_eq!(req.auth.as_deref(), Some("Bearer h.e30.s"));
            overlap_srv.call(|| ());
            bodies_srv
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&req.body).to_string());
            let done = uploaded_srv.fetch_add(1, Ordering::SeqCst) + 1;
            if done == GROUPS {
                (
                    201,
                    r#"{"success":true,"errors":[],"result":{"jwt":"comp-multipart"}}"#.to_string(),
                )
            } else {
                (
                    201,
                    r#"{"success":true,"errors":[],"result":{}}"#.to_string(),
                )
            }
        });

        let api = Api::for_test(server.base.clone(), "acc", "acct-token");
        let res = upload(&api, "site", &dir, &entries).expect("multipart upload succeeds");

        assert_eq!(
            res,
            Uploaded {
                jwt: "comp-multipart".to_string(),
                sent: GROUPS,
                mode: Some(Mode::Multipart),
                requests: GROUPS
            }
        );
        assert_eq!(
            overlap.peak(),
            MAX_UPLOAD_CONCURRENCY,
            "expected exactly MAX_UPLOAD_CONCURRENCY uploads in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");

        let all_bodies = bodies.lock().unwrap().join("\n");
        for (i, e) in entries.iter().enumerate() {
            let expected_b64 = hermet_syntax::base64(format!("console.log({i});").as_bytes());
            assert!(all_bodies.contains(&e.hash), "missing hash {}", e.hash);
            assert!(
                all_bodies.contains(&expected_b64),
                "missing base64 payload for f{i}.js"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upload_single_asset_mode_and_out_of_order_completion_jwt() {
        use std::sync::Arc;
        use std::time::Duration;

        let single_jwt = "h.eyJ3cmFuZ2xlcl9zaW5nbGVfYXNzZXRfdXBsb2FkcyI6dHJ1ZX0.s";
        let dir = temp_public_dir(
            "single-ooo",
            &[
                ("a.txt", b"alpha"),
                ("b.txt", b"beta"),
                ("c.txt", b"gamma"),
                ("d.txt", b"delta"),
            ],
        );
        let entries = manifest(&dir).unwrap();
        let bucket = entries
            .iter()
            .map(|e| format!("\"{}\"", e.hash))
            .collect::<Vec<_>>()
            .join(",");

        let seq = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::<(String, Vec<u8>, Option<String>)>::new()));
        let seq_srv = Arc::clone(&seq);
        let seen_srv = Arc::clone(&seen);

        let server = MockServer::start(move |req| {
            if req.path.ends_with("/assets-upload-session") {
                return (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":{{"jwt":"{single_jwt}","buckets":[[{bucket}]]}}}}"#
                    ),
                );
            }
            assert_eq!(
                req.auth.as_deref(),
                Some(&format!("Bearer {single_jwt}")[..])
            );
            let n = seq_srv.fetch_add(1, Ordering::SeqCst);
            seen_srv.lock().unwrap().push((
                req.path.clone(),
                req.body.clone(),
                req.content_type.clone(),
            ));
            if n == 0 {
                // Return completion JWT immediately on the first upload; later uploads finish after it with {}.
                (
                    201,
                    r#"{"success":true,"errors":[],"result":{"jwt":"comp-ooo"}}"#.to_string(),
                )
            } else {
                std::thread::sleep(Duration::from_millis(60));
                (
                    201,
                    r#"{"success":true,"errors":[],"result":{}}"#.to_string(),
                )
            }
        });

        let api = Api::for_test(server.base.clone(), "acc", "acct-token");
        let res = upload(&api, "site", &dir, &entries).expect("single-asset upload succeeds");
        assert_eq!(
            res,
            Uploaded {
                jwt: "comp-ooo".to_string(),
                sent: 4,
                mode: Some(Mode::Single),
                requests: 4
            }
        );

        let log = seen.lock().unwrap();
        assert_eq!(log.len(), 4);
        for e in &entries {
            let want_path = format!("/accounts/acc/workers/assets/upload/{}", e.hash);
            let item = log
                .iter()
                .find(|(p, _, _)| p == &want_path)
                .expect("uploaded hash path");
            assert_eq!(item.2.as_deref(), Some("text/plain; charset=utf-8"));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upload_fails_fast_and_stops_queued_groups() {
        use std::sync::Arc;
        use std::time::Duration;

        const GROUPS: usize = 12;
        let files: Vec<(String, Vec<u8>)> = (0..GROUPS)
            .map(|i| (format!("g{i:02}.txt"), format!("body-{i}").into_bytes()))
            .collect();
        let file_refs: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        let dir = temp_public_dir("fail-fast", &file_refs);
        let entries = manifest(&dir).unwrap();
        let buckets_json = entries
            .iter()
            .map(|e| format!("[\"{}\"]", e.hash))
            .collect::<Vec<_>>()
            .join(",");

        let upload_requests = Arc::new(AtomicUsize::new(0));
        let upload_requests_srv = Arc::clone(&upload_requests);

        let server = MockServer::start(move |req| {
            if req.path.ends_with("/assets-upload-session") {
                return (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":{{"jwt":"h.e30.s","buckets":[{buckets_json}]}}}}"#
                    ),
                );
            }
            let n = upload_requests_srv.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                (
                    500,
                    r#"{"success":false,"errors":[{"code":10000,"message":"boom"}],"result":null}"#
                        .to_string(),
                )
            } else {
                std::thread::sleep(Duration::from_millis(80));
                (
                    201,
                    r#"{"success":true,"errors":[],"result":{}}"#.to_string(),
                )
            }
        });

        let api = Api::for_test(server.base.clone(), "acc", "acct-token");
        let err = upload(&api, "site", &dir, &entries).unwrap_err();
        assert!(
            err.contains("failed to upload") && err.contains("boom"),
            "{err}"
        );
        let sent_reqs = upload_requests.load(Ordering::SeqCst);
        assert!(
            sent_reqs < GROUPS,
            "expected fail-fast to stop queued groups, sent {sent_reqs} of {GROUPS}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upload_rejects_file_modified_after_manifest_check() {
        use std::sync::Arc;

        let dir = temp_public_dir(
            "hash-mismatch",
            &[("a.txt", b"original-a"), ("b.txt", b"original-b")],
        );
        let entries = manifest(&dir).unwrap();
        let buckets_json = entries
            .iter()
            .map(|e| format!("[\"{}\"]", e.hash))
            .collect::<Vec<_>>()
            .join(",");

        // Mutate a.txt before upload starts to simulate a concurrent build modifying a public file.
        fs::write(dir.join("a.txt"), b"mutated-a").unwrap();

        let uploaded_bodies = Arc::new(Mutex::new(Vec::<String>::new()));
        let uploaded_bodies_srv = Arc::clone(&uploaded_bodies);
        let server = MockServer::start(move |req| {
            if req.path.ends_with("/assets-upload-session") {
                return (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":{{"jwt":"h.e30.s","buckets":[{buckets_json}]}}}}"#
                    ),
                );
            }
            uploaded_bodies_srv
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&req.body).to_string());
            (
                201,
                r#"{"success":true,"errors":[],"result":{"jwt":"comp"}}"#.to_string(),
            )
        });

        let api = Api::for_test(server.base.clone(), "acc", "acct-token");
        let err = upload(&api, "site", &dir, &entries).unwrap_err();
        assert!(err.contains("/a.txt changed after it was checked"), "{err}");
        let mutated_b64 = hermet_syntax::base64(b"mutated-a");
        assert!(
            uploaded_bodies
                .lock()
                .unwrap()
                .iter()
                .all(|b| !b.contains(&mutated_b64)),
            "mutated file content must never be sent"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A `Read` wrapper that returns at most `max_chunk` bytes per call to exercise carry-over across short reads.
    struct ShortReader<'a> {
        data: &'a [u8],
        max_chunk: usize,
    }

    impl Read for ShortReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.data.len().min(buf.len()).min(self.max_chunk);
            buf[..n].copy_from_slice(&self.data[..n]);
            self.data = &self.data[n..];
            Ok(n)
        }
    }

    #[test]
    fn streaming_hash_matches_hash_across_sizes_and_short_reads() {
        let mut raw_buf = vec![0u8; HASH_CHUNK_BYTES];
        let mut b64_buf = vec![0u8; HASH_B64_BYTES];

        // Empty input with and without extension
        for ext in ["", "txt", "html"] {
            let streamed = hash_reader(
                io::Cursor::new(b"".as_slice()),
                ext,
                &mut raw_buf,
                &mut b64_buf,
            )
            .unwrap();
            assert_eq!(streamed, hash(b"", ext), "empty ext={ext}");
        }

        // Every length 1..=64 bytes, with both full reads and adversarial short reads (1, 2, 5, 7 bytes)
        for len in 1..=64usize {
            let bytes: Vec<u8> = (0..len).map(|i| ((i * 37 + 13) & 0xff) as u8).collect();
            for ext in ["", "js"] {
                let expected = hash(&bytes, ext);
                let streamed = hash_reader(
                    io::Cursor::new(bytes.as_slice()),
                    ext,
                    &mut raw_buf,
                    &mut b64_buf,
                )
                .unwrap();
                assert_eq!(streamed, expected, "len={len} ext={ext}");
                for step in [1, 2, 5, 7] {
                    let short = hash_reader(
                        ShortReader {
                            data: &bytes,
                            max_chunk: step,
                        },
                        ext,
                        &mut raw_buf,
                        &mut b64_buf,
                    )
                    .unwrap();
                    assert_eq!(
                        short, expected,
                        "short read len={len} step={step} ext={ext}"
                    );
                }
            }
        }

        // Multi-chunk inputs larger than HASH_CHUNK_BYTES (200 KiB + 0, 1, 2 bytes so len % 3 covers 0, 1, 2)
        let base = 200 * 1024;
        for rem in 0..3usize {
            let len = base - (base % 3) + rem;
            assert_eq!(len % 3, rem);
            let bytes: Vec<u8> = (0..len)
                .map(|i| ((i * 29 + rem * 7) & 0xff) as u8)
                .collect();
            for ext in ["", "wasm"] {
                let expected = hash(&bytes, ext);
                let streamed = hash_reader(
                    io::Cursor::new(bytes.as_slice()),
                    ext,
                    &mut raw_buf,
                    &mut b64_buf,
                )
                .unwrap();
                assert_eq!(
                    streamed, expected,
                    "multi-chunk len={len} rem={rem} ext={ext}"
                );
                // Also verify with a small 9-byte raw buffer to force many chunk boundaries
                let mut tiny_raw = [0u8; 9];
                let mut tiny_b64 = [0u8; 12];
                let short = hash_reader(
                    ShortReader {
                        data: &bytes,
                        max_chunk: 5,
                    },
                    ext,
                    &mut tiny_raw,
                    &mut tiny_b64,
                )
                .unwrap();
                assert_eq!(
                    short, expected,
                    "multi-chunk short read len={len} rem={rem} ext={ext}"
                );
            }
        }
    }

    #[test]
    fn manifest_hashes_multi_file_tree_deterministically() {
        let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
        owned.push(("_headers".to_string(), b"/*\n  X-Test: 1\n".to_vec()));
        owned.push(("_redirects".to_string(), b"/old /new 301\n".to_vec()));
        owned.push(("empty".to_string(), Vec::new()));
        for i in 0..20usize {
            let subdir = match i % 3 {
                0 => format!("assets/chunk-{i:02}.js"),
                1 => format!("img/nested/pic-{i:02}.png"),
                _ => format!("pages/p{i:02}.html"),
            };
            // Mix small, boundary, and multi-chunk (> 48 KiB) payloads
            let len = if i == 0 {
                HASH_CHUNK_BYTES + 1
            } else if i == 1 {
                HASH_CHUNK_BYTES * 2 + 2
            } else {
                i * 19 + (i % 3)
            };
            let data: Vec<u8> = (0..len).map(|j| ((i * 53 + j * 11) & 0xff) as u8).collect();
            owned.push((subdir, data));
        }

        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(p, b)| (p.as_str(), b.as_slice()))
            .collect();
        let dir = temp_public_dir("multi-tree", &refs);

        let mut expected: Vec<Entry> = owned
            .iter()
            .filter(|(rel, _)| !META_FILES.contains(&rel.as_str()))
            .map(|(rel, data)| {
                let ext = Path::new(rel)
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("");
                Entry {
                    path: format!("/{rel}"),
                    hash: hash(data, ext),
                    size: data.len() as u64,
                }
            })
            .collect();
        expected.sort_by(|a, b| a.path.cmp(&b.path));

        let actual = manifest(&dir).unwrap();
        assert_eq!(actual, expected);
        assert!(actual.windows(2).all(|w| w[0].path < w[1].path));

        // Repeated calls produce identical sorted manifests
        assert_eq!(manifest(&dir).unwrap(), actual);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_propagates_read_error_and_fails_fast() {
        use std::time::Duration;

        // 1. Verify worker pool fails fast and stops pulling queued files on error.
        let pending: Vec<PendingAsset> = (0..24)
            .map(|i| PendingAsset {
                full_path: PathBuf::from(format!("f{i:02}.txt")),
                rel: format!("f{i:02}.txt"),
                size: 10,
            })
            .collect();
        let started = AtomicUsize::new(0);
        let err = hash_pending_files(&pending, 4, |file, _, _| {
            let n = started.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err(format!("cannot read {}: simulated failure", file.rel))
            } else {
                std::thread::sleep(Duration::from_millis(60));
                Ok(hash(b"ok", "txt"))
            }
        })
        .unwrap_err();
        assert!(
            err.contains("cannot read") && err.contains("simulated failure"),
            "{err}"
        );
        let count = started.load(Ordering::SeqCst);
        assert!(
            count < pending.len(),
            "expected fail-fast to stop queued files, started {count} of {}",
            pending.len()
        );

        // 2. End-to-end check on Unix (non-root) that manifest surfaces an unreadable file with the exact error prefix.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = temp_public_dir(
                "unreadable",
                &[("a.txt", b"alpha"), ("b.txt", b"beta"), ("c.txt", b"gamma")],
            );
            let locked = dir.join("b.txt");
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
            // Skip assertion only if running as root where mode 000 is still readable
            if fs::File::open(&locked).is_err() {
                let err = manifest(&dir).unwrap_err();
                assert!(err.starts_with("cannot read b.txt:"), "{err}");
            }
            let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o644));
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    #[ignore]
    fn bench_manifest_64mb() {
        use std::time::Instant;

        const FILE_COUNT: usize = 64;
        const FILE_SIZE: usize = 1024 * 1024;
        let dir = std::env::temp_dir().join(format!("hermet-assets-bench-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut payload = vec![0u8; FILE_SIZE];
        for i in 0..FILE_COUNT {
            for (j, b) in payload.iter_mut().enumerate() {
                *b = ((i * 31 + j * 17) & 0xff) as u8;
            }
            fs::write(dir.join(format!("asset-{i:02}.bin")), &payload).unwrap();
        }

        // Warmup
        let warm = manifest(&dir).unwrap();
        assert_eq!(warm.len(), FILE_COUNT);

        let mut samples_ms = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let entries = manifest(&dir).unwrap();
            let elapsed = start.elapsed();
            assert_eq!(entries.len(), FILE_COUNT);
            samples_ms.push(elapsed.as_secs_f64() * 1000.0);
        }
        samples_ms.sort_by(|a, b| a.total_cmp(b));
        let median = samples_ms[samples_ms.len() / 2];
        println!("bench_manifest_64mb: samples_ms={samples_ms:.2?} median_ms={median:.2}");
        let _ = fs::remove_dir_all(&dir);
    }
}
