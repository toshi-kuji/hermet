//! The private connection from the CLI to the workerd started for this mode.
use super::{json_string, Admin, Json, ADMIN_FILE};
use std::{
    fs, io,
    net::TcpListener,
    path::{Path, PathBuf},
    time::Duration,
};

const RESTART: &str = "stop the previous hermet dev and restart it with this CLI";
const LOCAL: &str = "127.0.0.1";

fn port(json: &Json) -> Option<u16> {
    match json.get("port")? {
        Json::Int(n) if (1..=65535).contains(n) => Some(*n as u16),
        _ => None,
    }
}

impl Admin {
    fn new(port: u16, token: &str, certificate: &str) -> Result<Self, String> {
        let invalid = || format!("invalid local certificate: {RESTART}");
        let certs =
            reqwest::Certificate::from_pem_bundle(certificate.as_bytes()).map_err(|_| invalid())?;
        if certs.len() != 1 {
            return Err(invalid());
        }
        // The certificate belongs to this launch only. No system trust roots, proxy, redirects or plaintext.
        let client = reqwest::blocking::Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .tls_certs_only(certs)
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| format!("cannot set up the local HTTPS client ({e}): {RESTART}"))?;
        Ok(Self {
            client,
            base: format!("https://{LOCAL}:{port}"),
            token: token.to_owned(),
        })
    }

    pub(super) fn read(text: &str) -> Result<Self, String> {
        let invalid = || format!("invalid or old {ADMIN_FILE}: {RESTART}");
        let json = Json::parse(text).ok_or_else(invalid)?;
        let port = port(&json).ok_or_else(invalid)?;
        let token = json
            .get("token")
            .and_then(Json::str)
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        let certificate = json
            .get("certificate")
            .and_then(Json::str)
            .ok_or_else(invalid)?;
        Self::new(port, token, certificate)
    }

    pub(super) fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        wait: Duration,
    ) -> reqwest::blocking::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .timeout(wait)
            .header("x-hermet-dev-token", &self.token)
    }
}

// The lock is outside the directory that --fresh replaces. Never unlink a lock file:
// a second opener might otherwise lock a different inode. Hold it across watch restarts.
pub(super) fn lock_mode(dir: &Path, mode: &str) -> Result<fs::File, String> {
    if mode.is_empty()
        || !mode
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err("invalid hermet dev mode name".into());
    }
    let dev = dir.join(".hermet").join("dev");
    let problem = |e| format!("cannot lock mode {mode} ({e})");
    fs::create_dir_all(&dev).map_err(problem)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dev.join(format!(".{mode}.lock")))
        .map_err(problem)?;
    lock.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => format!("a hermet dev is already running for mode {mode} here. Stop it first, or run the other one with another --mode"),
        fs::TryLockError::Error(e) => problem(e),
    })?;
    Ok(lock)
}

// A CLI killed without its child, or an older CLI without the lock, may still have a
// server here. Only discard its file when the port is free. Never probe a legacy HTTP port.
pub(super) fn check_previous(file: &Path) -> Result<(), String> {
    let text = match fs::read_to_string(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("cannot read {} ({e})", file.display())),
        Ok(text) => text,
    };
    let unknown = || {
        format!("cannot confirm that the previous hermet dev stopped. Remove {} and retry only after confirming that neither hermet dev nor its workerd is running for this site and mode", file.display())
    };
    let port = Json::parse(&text)
        .as_ref()
        .and_then(port)
        .ok_or_else(unknown)?;
    if TcpListener::bind((LOCAL, port)).is_err() {
        let admin = Admin::read(&text).map_err(|_| unknown())?;
        match admin.post_within("/whoami", String::new(), Duration::from_secs(5)) {
            Ok((200, body)) if body.trim() == "hermet dev" => {
                return Err(format!(
                    "a hermet dev is already running on admin port {port}. Stop it first"
                ))
            }
            _ => return Err(unknown()),
        }
    }
    fs::remove_file(file).map_err(|e| format!("cannot remove {} ({e})", file.display()))
}

/// The admin socket, on a port the system chooses, and that port. It is not the site's (`site`), which is free until workerd
/// opens it, so the system can choose it too.
pub(super) fn listen(site: u16) -> io::Result<(TcpListener, u16)> {
    not_on(site, TcpListener::bind((LOCAL, 0))?)
}

fn not_on(site: u16, first: TcpListener) -> io::Result<(TcpListener, u16)> {
    let port = first.local_addr()?.port();
    if port != site {
        return Ok((first, port));
    }
    // `first` is open until this returns, so the system chooses another port
    let other = TcpListener::bind((LOCAL, 0))?;
    let port = other.local_addr()?.port();
    Ok((other, port))
}

/// Only workerd needs the private key. It reads these two files while parsing its
/// configuration; remove them as soon as the admin socket is ready, or on error.
pub(super) struct StartupFiles {
    key: PathBuf,
    cert: PathBuf,
}

impl StartupFiles {
    pub(super) fn prepare(
        folder: &Path,
        port: u16,
        token: &str,
    ) -> Result<(Self, Admin, String), String> {
        let pair = rcgen::generate_simple_self_signed(vec![LOCAL.to_owned()])
            .map_err(|e| format!("cannot create the local certificate ({e})"))?;
        let pem = pair.cert.pem();
        let admin = Admin::new(port, token, &pem)?;
        let files = Self {
            key: folder.join("admin-key.pem"),
            cert: folder.join("admin-cert.pem"),
        };
        super::write_private(&files.key, &pair.signing_key.serialize_pem())
            .and_then(|_| super::write_private(&files.cert, &pem))
            .map_err(|e| format!("cannot write the local TLS files ({e})"))?;
        let text = format!(
            "{{\"port\":{port},\"token\":{},\"pid\":{},\"certificate\":{}}}\n",
            json_string(token),
            std::process::id(),
            json_string(&pem)
        );
        Ok((files, admin, text))
    }

    pub(super) fn finish(self) -> io::Result<()> {
        fs::remove_file(&self.key)?;
        fs::remove_file(&self.cert)
    }
}

impl Drop for StartupFiles {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.key);
        let _ = fs::remove_file(&self.cert);
    }
}

pub(super) struct AdminFile {
    path: PathBuf,
    text: String,
}

impl AdminFile {
    pub(super) fn publish(path: PathBuf, text: String) -> Result<Self, String> {
        super::write_private(&path, &text)
            .map_err(|e| format!("cannot write {} ({e})", path.display()))?;
        Ok(Self { path, text })
    }
}

impl Drop for AdminFile {
    fn drop(&mut self) {
        if fs::read_to_string(&self.path).ok().as_ref() == Some(&self.text) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn folder() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("hermet-admin-{}", super::super::token().unwrap()));
        super::super::private_dir(&path).unwrap();
        path
    }

    #[test]
    fn mode_lock_survives_storage_replacement_and_releases_on_close() {
        let site = folder();
        let first = lock_mode(&site, "default").unwrap();
        let storage = site.join(".hermet/dev/default");
        fs::create_dir(&storage).unwrap();
        fs::remove_dir(&storage).unwrap();
        assert!(lock_mode(&site, "default")
            .unwrap_err()
            .contains("already running"));
        drop(lock_mode(&site, "other").unwrap());
        drop(first);
        // Other tests start programs at the same time. A process that is just starting has a copy of every open file,
        // the lock's included, until its program runs: the lock can be held a moment longer
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let again = loop {
            match lock_mode(&site, "default") {
                Err(e) if e.contains("already running") && std::time::Instant::now() < end => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                result => break result,
            }
        };
        drop(again.unwrap());
        fs::remove_dir_all(site).unwrap();
    }

    #[test]
    fn the_admin_port_is_not_the_port_of_the_site() {
        let first = TcpListener::bind((LOCAL, 0)).unwrap();
        let given = first.local_addr().unwrap().port();
        let (listener, port) = not_on(given, first).unwrap();
        assert_ne!(port, given);
        assert_eq!(listener.local_addr().unwrap().port(), port);
        // Any other port is kept
        assert_eq!(not_on(given, listener).unwrap().1, port);
    }

    #[test]
    fn old_or_unreadable_metadata_cannot_authorize_a_request_or_clear_live_storage() {
        let path = folder();
        let file = path.join(ADMIN_FILE);
        let listener = TcpListener::bind((LOCAL, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let old = format!("{{\"port\":{port},\"token\":\"test\"}}");
        for text in ["bad json", &old] {
            fs::write(&file, text).unwrap();
            assert!(Admin::read(text).is_err());
            let error = check_previous(&file).unwrap_err();
            assert!(error.contains(&file.display().to_string()));
            assert!(error.contains("only after confirming") && error.contains("workerd"));
            assert!(file.exists());
        }
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(listener);
        // As in the test of the lock above: a program that another test is starting can hold the port a moment longer
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while check_previous(&file).is_err() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        check_previous(&file).unwrap();
        assert!(!file.exists());
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn published_metadata_is_private_and_only_its_own_generation_is_removed() {
        let path = folder();
        let file = path.join(ADMIN_FILE);
        let (startup, _, text) = StartupFiles::prepare(&path, 44000, "test").unwrap();
        assert!(!text.contains("PRIVATE KEY"));
        assert!(Admin::read(&text).is_ok());
        assert!(Admin::new(44000, "test", "invalid").is_err());
        assert!(Admin::new(
            44000,
            "test",
            &fs::read_to_string(&startup.cert).unwrap().repeat(2)
        )
        .is_err());
        assert!(!file.exists());
        let old = AdminFile::publish(file.clone(), text.clone()).unwrap();
        #[cfg(unix)]
        for p in [&startup.key, &startup.cert, &file] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        startup.finish().unwrap();
        assert!(!path.join("admin-key.pem").exists());
        let (new_startup, _, next) = StartupFiles::prepare(&path, 44000, "test").unwrap();
        assert_ne!(text, next);
        let current = AdminFile::publish(file.clone(), next.clone()).unwrap();
        drop(old);
        assert_eq!(fs::read_to_string(&file).unwrap(), next);
        drop(current);
        assert!(!file.exists());
        drop(new_startup);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn admin_tls_trusts_only_this_launch_and_does_not_follow_redirects() {
        for (same_certificate, redirect) in [(true, false), (false, false), (true, true)] {
            let listener = TcpListener::bind((LOCAL, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let pair = rcgen::generate_simple_self_signed(vec![LOCAL.to_owned()]).unwrap();
            let pem = if same_certificate {
                pair.cert.pem()
            } else {
                rcgen::generate_simple_self_signed(vec![LOCAL.to_owned()])
                    .unwrap()
                    .cert
                    .pem()
            };
            let admin = Admin::new(port, "fixture", &pem).unwrap();
            let config = rustls::ServerConfig::builder_with_provider(
                rustls::crypto::aws_lc_rs::default_provider().into(),
            )
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![pair.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(pair.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut tls = rustls::StreamOwned::new(
                    rustls::ServerConnection::new(config.into()).unwrap(),
                    socket,
                );
                let mut buf = [0; 2048];
                if !same_certificate {
                    assert!(matches!(tls.read(&mut buf), Err(_) | Ok(0)));
                    return;
                }
                let mut n = 0;
                while !buf[..n].windows(4).any(|s| s == b"\r\n\r\n") {
                    let read = tls.read(&mut buf[n..]).unwrap();
                    assert!(read > 0);
                    n += read;
                }
                let headers = std::str::from_utf8(&buf[..n]).unwrap().to_ascii_lowercase();
                assert!(headers.contains("x-hermet-dev-token: fixture"));
                let response = if redirect {
                    "307 Temporary Redirect\r\nLocation: /again"
                } else {
                    "200 OK"
                };
                write!(tls, "HTTP/1.1 {response}\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhermet dev\n").unwrap();
                tls.flush().unwrap();
            });
            let response = admin.post_within("/whoami", String::new(), Duration::from_secs(5));
            if same_certificate {
                assert_eq!(
                    response.unwrap(),
                    (if redirect { 307 } else { 200 }, "hermet dev\n".to_string())
                );
            } else {
                assert!(response.is_err());
            }
            server.join().unwrap();
        }
    }
}
