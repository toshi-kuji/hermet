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

use std::{fs, path::Path};

use crate::{
    api::{Api, Body},
    json::Json,
};

/// Size limit for a single file (25 MiB, same as Wrangler)
const MAX_ASSET_SIZE: u64 = 25 * 1024 * 1024;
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

/// Same hash as Wrangler: the first 32 hex digits of the BLAKE3 of the content's base64 joined with the extension (without `.`; empty if none).
pub(crate) fn hash(contents: &[u8], extension: &str) -> String {
    let mut text = hermet_syntax::base64(contents);
    text.push_str(extension);
    blake3::hash(text.as_bytes()).to_hex()[..32].to_string()
}

/// File type, looked up by extension in the same table as Wrangler (`mime_table.rs`, generated from the mime table bundled in the pinned Wrangler).
/// text/ types get a charset (same as Wrangler's getContentType).
/// Unknown extensions and files without an extension give `None` (sent as `application/null`, as Wrangler does; Cloudflare then serves them
/// without a Content-Type).
pub(crate) fn content_type(path: &str) -> Option<String> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    let at = crate::mime_table::MIME_TABLE.binary_search_by(|(e, _)| (*e).cmp(ext.as_str())).ok()?;
    let t = crate::mime_table::MIME_TABLE[at].1;
    Some(if t.starts_with("text/") && !t.contains("charset") { format!("{t}; charset=utf-8") } else { t.to_string() })
}

/// The list of files in the public directory (in path order). `.assetsignore` is not supported yet (stops if present).
/// Stops if a Pages `_worker.js` (file or folder) is at the top level (same as Wrangler's errorOnLegacyPagesWorkerJSAsset,
/// because it would serve server-side code as a public file. Wrangler allows it with .assetsignore; that is not supported here).
pub(crate) fn manifest(dir: &Path) -> Result<Vec<Entry>, String> {
    if !dir.is_dir() {
        return Err(format!("the public directory {} does not exist ([assets] directory; the build writes it)", dir.display()));
    }
    if dir.join(".assetsignore").exists() {
        return Err(format!("{} contains .assetsignore. hermet deploy does not support .assetsignore yet", dir.display()));
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<Entry>) -> Result<(), String> {
    for e in fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let path = e.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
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
            return Err(format!("{rel} is {} bytes. A public file can be at most 25 MiB", meta.len()));
        }
        let contents = fs::read(&path).map_err(|e| format!("cannot read {rel}: {e}"))?;
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
        out.push(Entry { path: format!("/{rel}"), hash: hash(&contents, ext), size: meta.len() });
    }
    Ok(())
}

/// Turns the list into the body of the upload-session API call: `{"manifest":{"/path":{"hash":"…","size":n}}}`.
pub(crate) fn manifest_json(entries: &[Entry]) -> String {
    let items: Vec<String> = entries.iter().map(|e| format!("{}:{{\"hash\":{},\"size\":{}}}", json(&e.path), json(&e.hash), e.size)).collect();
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
pub(crate) fn upload(api: &Api, name: &str, dir: &Path, entries: &[Entry]) -> Result<Uploaded, String> {
    let reply = api.call("POST", &format!("/workers/scripts/{name}/assets-upload-session"), &[], Body::Json(&manifest_json(entries)))?;
    if !reply.ok() {
        return Err(format!("cannot start the upload: {}", reply.describe()));
    }
    let result = reply.result().ok_or("the upload session response has no result")?;
    let jwt = result.get("jwt").and_then(Json::str).filter(|j| !j.is_empty()).ok_or("the upload session response has no jwt")?.to_string();
    let mut buckets: Vec<Vec<&Entry>> = Vec::new();
    for bucket in result.get("buckets").map(Json::list).unwrap_or_default() {
        let mut files = Vec::new();
        for h in bucket.list() {
            let h = h.str().ok_or("a hash in buckets is not a string")?;
            files.push(entries.iter().find(|e| e.hash == h).ok_or_else(|| format!("the server asked for a hash that is not in the manifest ({h})"))?);
        }
        if !files.is_empty() {
            buckets.push(files);
        }
    }
    // Nothing to send: the upload-session JWT is the completion token as is
    if buckets.is_empty() {
        return Ok(Uploaded { jwt, sent: 0, mode: None, requests: 0 });
    }
    let single = single_asset_uploads(&jwt);
    let mut completion: Option<String> = None;
    let mut sent = 0;
    let mut requests = 0;
    let groups: Vec<Vec<&Entry>> = if single { buckets.into_iter().flatten().map(|e| vec![e]).collect() } else { buckets };
    for files in groups {
        // A file is read again here to be sent (the public files are not all kept in memory). It is sent under the hash it
        // was listed with, so it must still be the content that was listed (and checked): if it changed in between
        // (another build of the same site), stop rather than send something that was never checked
        let read = |e: &Entry| -> Result<Vec<u8>, String> {
            let file = dir.join(e.path.trim_start_matches('/'));
            let bytes = fs::read(&file).map_err(|err| format!("cannot read {}: {err}", e.path))?;
            let ext = file.extension().and_then(|x| x.to_str()).unwrap_or("");
            if hash(&bytes, ext) != e.hash {
                return Err(format!("{} changed after it was checked (is another build of this site running?). It was not sent", e.path));
            }
            Ok(bytes)
        };
        let reply = if single {
            let e = files[0];
            let bytes = read(e)?;
            let kind = content_type(&e.path).unwrap_or_else(|| "application/null".to_string());
            api.call_as(&jwt, "POST", &format!("/workers/assets/upload/{}", e.hash), &[], Body::Bytes { bytes, content_type: &kind })?
        } else {
            let mut parts = Vec::new();
            for e in &files {
                parts.push((e.hash.clone(), hermet_syntax::base64(&read(e)?), content_type(&e.path).unwrap_or_else(|| "application/null".to_string())));
            }
            api.call_as(&jwt, "POST", "/workers/assets/upload?base64=true", &[], Body::Assets(&parts))?
        };
        if !reply.ok() {
            let names: Vec<&str> = files.iter().map(|e| e.path.as_str()).collect();
            return Err(format!("failed to upload {}: {}", names.join(", "), reply.describe()));
        }
        sent += files.len();
        requests += 1;
        if let Some(j) = reply.result().and_then(|r| r.get("jwt")).and_then(Json::str).filter(|j| !j.is_empty()) {
            completion = Some(j.to_string());
        }
    }
    let jwt = completion.ok_or("no completion token (jwt) was returned for the upload")?;
    Ok(Uploaded { jwt, sent, mode: Some(if single { Mode::Single } else { Mode::Multipart }), requests })
}

/// Whether the upload-session JWT payload has `wrangler_single_asset_uploads: true` (Cloudflare's signal to send files one at a time; same as Wrangler).
fn single_asset_uploads(jwt: &str) -> bool {
    let Some(payload) = jwt.split('.').nth(1) else { return false };
    let Some(bytes) = base64url_decode(payload) else { return false };
    let Some(json) = std::str::from_utf8(&bytes).ok().and_then(Json::parse) else { return false };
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
        for (p, t) in [("/a.html", Some("text/html; charset=utf-8")), ("/assets/x.0123.js", Some("text/javascript; charset=utf-8")), ("/manifest.webmanifest", Some("application/manifest+json")), ("/favicon.svg", Some("image/svg+xml")), ("/i.ICO", Some("image/vnd.microsoft.icon")), ("/f.woff2", Some("font/woff2")), ("/README", None), ("/x.unknown", None)] {
            assert_eq!(content_type(p).as_deref(), t, "{p}");
        }
        // Review (2026-11-22): types Wrangler knows must match too, even for files Hermet does not write itself (files the site's build puts there).
        // Pair .vtt captions with an extension nobody knows
        assert_eq!(content_type("/captions/ja.vtt").as_deref(), Some("text/vtt; charset=utf-8"));
        assert_eq!(content_type("/captions/ja.hermet-unknown-ext"), None);
        for (p, t) in [("/a.md", "text/markdown; charset=utf-8"), ("/a.mp3", "audio/mpeg"), ("/a.pdf", "application/pdf"), ("/a.xml", "application/xml"), ("/a.txt", "text/plain; charset=utf-8"), ("/a.tar.gz", "application/gzip")] {
            assert_eq!(content_type(p).as_deref(), Some(t), "{p}");
        }
        // Files without an extension, and files that are just a leading ".", have no type (same as mime's getType)
        assert_eq!((content_type("/LICENSE"), content_type("/.well-known/.hidden")), (None, None));
        // The table is sorted by extension for binary search, with no duplicates
        assert!(crate::mime_table::MIME_TABLE.windows(2).all(|w| w[0].0 < w[1].0));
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
            assert!(e.contains("_worker.js") && e.contains("server-side code"), "{e}");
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
        assert_eq!(m.iter().map(|e| (e.path.as_str(), e.size)).collect::<Vec<_>>(), [("/assets/x.js", 1), ("/index.html", 8)]);
        assert_eq!(m[0].hash, hash(b"x", "js"));
        assert_eq!(manifest_json(&m[..1]), format!("{{\"manifest\":{{\"/assets/x.js\":{{\"hash\":\"{}\",\"size\":1}}}}}}", m[0].hash));
        fs::write(d.join(".assetsignore"), "x").unwrap();
        assert!(manifest(&d).unwrap_err().contains(".assetsignore"));
        let _ = fs::remove_dir_all(&d);
        assert!(manifest(&d).unwrap_err().contains("does not exist"));
    }

    #[test]
    fn reads_the_single_upload_mark() {
        let jwt = |payload: &str| format!("h.{}.s", hermet_syntax::base64(payload.as_bytes()).replace('+', "-").replace('/', "_").trim_end_matches('='));
        assert!(single_asset_uploads(&jwt(r#"{"wrangler_single_asset_uploads":true}"#)));
        assert!(!single_asset_uploads(&jwt(r#"{"wrangler_single_asset_uploads":false}"#)));
        assert!(!single_asset_uploads(&jwt("{}")) && !single_asset_uploads("x") && !single_asset_uploads("a.!!.b"));
    }
}
