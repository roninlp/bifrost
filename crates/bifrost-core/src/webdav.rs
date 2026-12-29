//! Minimal WebDAV backup client (PUT/GET/MKCOL/DELETE) over the existing blocking reqwest stack.
//!
//! Credentials are sent only as HTTP Basic auth to the configured URL; errors never include
//! the password or the full request URL, and logs/notices only mention status codes.

use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::Method;
use reqwest::blocking::Client;

use crate::backup::MAX_BACKUP_BYTES;
use crate::model::WebDavSettings;

pub const WEBDAV_FILE_NAME: &str = "bifrost-backup.json";
pub const DEFAULT_WEBDAV_DIR: &str = "bifrost_backup";
const USER_AGENT: &str = concat!("Bifrost/", env!("CARGO_PKG_VERSION"));

const SEGMENT_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b' ');

fn enc_segment(s: &str) -> String {
    utf8_percent_encode(s, SEGMENT_ENCODE).to_string()
}

fn short_err(e: reqwest::Error) -> String {
    let text = e.without_url().to_string();
    let clean = text.trim().replace(['\n', '\r'], " ");
    if clean.chars().count() > 140 {
        let cut: String = clean.chars().take(139).collect();
        format!("{cut}…")
    } else {
        clean
    }
}

/// Normalize a WebDAV directory path (strip slashes, default `bifrost_backup`, reject `..`).
pub fn normalize_directory(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(DEFAULT_WEBDAV_DIR.to_string());
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        let seg = seg.trim();
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("WebDAV directory cannot contain '..'".to_string());
        }
        if seg.chars().any(|c| c.is_control()) {
            return Err("WebDAV directory contains invalid control characters".to_string());
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        Ok(DEFAULT_WEBDAV_DIR.to_string())
    } else {
        Ok(parts.join("/"))
    }
}

pub fn validate_url(raw: &str) -> Result<url::Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("WebDAV URL is required".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("WebDAV URL cannot contain spaces".to_string());
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Invalid WebDAV URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("WebDAV URL must be an http(s) URL with a host".to_string());
    }
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain("localhost")) => true,
        _ => false,
    };
    if parsed.scheme() != "https" && !loopback {
        return Err("WebDAV backups require HTTPS except on localhost".into());
    }
    Ok(parsed)
}

/// Validate the full WebDAV configuration (empty URL is only allowed when everything is empty
/// and the caller is just clearing settings).
pub fn validate_settings(settings: &WebDavSettings) -> Result<(), String> {
    validate_url(&settings.url)?;
    if settings.username.chars().any(|c| c.is_control())
        || settings.password.chars().any(|c| c.is_control())
    {
        return Err("WebDAV username/password cannot contain control characters".to_string());
    }
    if settings.username.trim().is_empty() && !settings.password.is_empty() {
        return Err("WebDAV username is required when a password is set".to_string());
    }
    normalize_directory(&settings.directory)?;
    Ok(())
}

/// Whether the settings can be saved (empty URL = remote backup disabled).
pub fn validate_settings_for_save(settings: &WebDavSettings) -> Result<(), String> {
    if settings.url.trim().is_empty() {
        if settings.username.trim().is_empty() && settings.password.is_empty() {
            normalize_directory(&settings.directory)?;
            return Ok(());
        }
        return Err("WebDAV URL is required".to_string());
    }
    validate_settings(settings)
}

/// Remote URL for `file` inside the normalized directory under the configured base URL.
pub fn remote_url(settings: &WebDavSettings, file: &str) -> Result<String, String> {
    let base = validate_url(&settings.url)?;
    let dir = normalize_directory(&settings.directory)?;
    let mut url = base;
    let mut path = url.path().trim_end_matches('/').to_string();
    if path.is_empty() {
        path.push('/');
    }
    let base_has_trailing = path.ends_with('/');
    if !base_has_trailing {
        path.push('/');
    }
    for (i, seg) in dir.split('/').enumerate() {
        if i > 0 {
            path.push('/');
        }
        path.push_str(&enc_segment(seg));
    }
    if !file.is_empty() {
        path.push('/');
        path.push_str(&enc_segment(file));
    } else {
        path.push('/');
    }
    url.set_path(&path);
    Ok(url.to_string())
}

fn dir_url(settings: &WebDavSettings) -> Result<String, String> {
    remote_url(settings, "")
}

fn client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("WebDAV client error: {}", short_err(e)))
}

fn request(
    client: &Client,
    method: Method,
    url: &str,
    settings: &WebDavSettings,
) -> reqwest::blocking::RequestBuilder {
    let mut req = client.request(method, url).header("User-Agent", USER_AGENT);
    if !settings.username.trim().is_empty() || !settings.password.is_empty() {
        req = req.basic_auth(settings.username.trim(), Some(&settings.password));
    }
    req
}

fn send(req: reqwest::blocking::RequestBuilder) -> Result<reqwest::blocking::Response, String> {
    req.send().map_err(|e| format!("WebDAV request failed: {}", short_err(e)))
}

fn status_error(action: &str, status: reqwest::StatusCode) -> String {
    let reason = status.canonical_reason().unwrap_or("");
    if reason.is_empty() {
        format!("WebDAV {action} failed: HTTP {}", status.as_u16())
    } else {
        format!("WebDAV {action} failed: HTTP {} {reason}", status.as_u16())
    }
}

fn ensure_dir(client: &Client, settings: &WebDavSettings) -> Result<(), String> {
    let url = dir_url(settings)?;
    let resp = send(request(client, Method::from_bytes(b"MKCOL").unwrap(), &url, settings))?;
    let status = resp.status();
    // 405 => collection already exists on most WebDAV servers; 409 means a missing parent.
    if status.is_success() || status.as_u16() == 405 {
        Ok(())
    } else if status.as_u16() == 409 {
        // Try creating parent paths one segment at a time.
        let dir = normalize_directory(&settings.directory)?;
        let mut partial = settings.clone();
        let mut acc = String::new();
        for seg in dir.split('/') {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            partial.directory = acc.clone();
            let purl = dir_url(&partial)?;
            let presp = send(request(
                client,
                Method::from_bytes(b"MKCOL").unwrap(),
                &purl,
                settings,
            ))?;
            let pst = presp.status();
            if !pst.is_success() && pst.as_u16() != 405 {
                return Err(status_error("MKCOL", pst));
            }
        }
        Ok(())
    } else {
        Err(status_error("MKCOL", status))
    }
}

/// Check connectivity: create the backup directory (idempotent), PUT a tiny probe file and
/// DELETE it. Returns `Ok(())` on success with a readable error otherwise.
pub fn check_connection(settings: &WebDavSettings) -> Result<(), String> {
    validate_settings(settings)?;
    let client = client()?;
    ensure_dir(&client, settings)?;
    let probe_name = format!(
        "bifrost-check-{}-{}.txt",
        std::process::id(),
        crate::model::now_unix()
    );
    let url = remote_url(settings, &probe_name)?;
    let resp = send(
        request(&client, Method::PUT, &url, settings)
            .header("Content-Type", "text/plain")
            .body("bifrost"),
    )?;
    let status = resp.status();
    if !status.is_success() {
        return Err(status_error("PUT", status));
    }
    // Best-effort cleanup of the probe file.
    if let Ok(resp) = request(&client, Method::DELETE, &url, settings).send() {
        let _ = resp.status();
    }
    Ok(())
}

/// Upload the backup JSON to the configured WebDAV directory/file.
pub fn put_backup(settings: &WebDavSettings, backup_text: &str) -> Result<(), String> {
    validate_settings(settings)?;
    if backup_text.len() > MAX_BACKUP_BYTES {
        return Err("Backup is too large to upload".to_string());
    }
    let client = client()?;
    ensure_dir(&client, settings)?;
    let url = remote_url(settings, WEBDAV_FILE_NAME)?;
    let resp = send(
        request(&client, Method::PUT, &url, settings)
            .header("Content-Type", "application/json")
            .body(backup_text.to_string()),
    )?;
    let status = resp.status();
    if !status.is_success() {
        return Err(status_error("PUT", status));
    }
    Ok(())
}

/// Download the backup JSON from the configured WebDAV directory/file.
pub fn get_backup(settings: &WebDavSettings) -> Result<String, String> {
    validate_settings(settings)?;
    let client = client()?;
    ensure_dir(&client, settings)?;
    let url = remote_url(settings, WEBDAV_FILE_NAME)?;
    let resp = send(request(&client, Method::GET, &url, settings))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(status_error("GET", status));
    }
    if let Some(len) = resp.content_length()
        && len as usize > MAX_BACKUP_BYTES
    {
        return Err(format!(
            "Remote backup is too large ({len} bytes; limit {MAX_BACKUP_BYTES})"
        ));
    }
    let bytes = crate::bounded_body(resp, MAX_BACKUP_BYTES)?;
    String::from_utf8(bytes).map_err(|_| "Remote backup is not valid UTF-8".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[derive(Default)]
    struct MockState {
        files: HashMap<String, Vec<u8>>,
        dirs: std::collections::HashSet<String>,
        auth: Option<String>,
        requests: Vec<(String, String)>,
    }

    struct MockWebDav {
        addr: String,
        state: Arc<Mutex<MockState>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockWebDav {
        fn start(auth: Option<&str>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            listener.set_nonblocking(true).unwrap();
            let state = Arc::new(Mutex::new(MockState {
                auth: auth.map(str::to_string),
                ..MockState::default()
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let st = state.clone();
            let sp = stop.clone();
            let handle = thread::spawn(move || {
                while !sp.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => handle_conn(stream, &st),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                addr,
                state,
                stop,
                handle: Some(handle),
            }
        }

        fn base_url(&self) -> String {
            format!("http://{}/dav", self.addr)
        }
    }

    impl Drop for MockWebDav {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn handle_conn(stream: std::net::TcpStream, state: &Arc<Mutex<MockState>>) {
        stream.set_nonblocking(false).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.trim().split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut headers = HashMap::new();
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).unwrap_or(0) == 0 {
                break;
            }
            let t = h.trim();
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; len];
        if len > 0 {
            let _ = reader.read_exact(&mut body);
        }
        let mut st = state.lock().unwrap();
        st.requests.push((method.clone(), path.clone()));
        let unauthorized = st.auth.as_ref().is_some_and(|expected| {
            headers.get("authorization").map(String::as_str) != Some(expected.as_str())
        });
        let (status, reason, resp_body): (u16, &str, Vec<u8>) = if unauthorized {
            (401, "Unauthorized", Vec::new())
        } else {
            match method.as_str() {
                "MKCOL" => {
                    if st.dirs.contains(&path) {
                        (405, "Method Not Allowed", Vec::new())
                    } else {
                        st.dirs.insert(path.clone());
                        (201, "Created", Vec::new())
                    }
                }
                "PUT" => {
                    if !st.dirs.iter().any(|d| path.starts_with(d.as_str())) {
                        (409, "Conflict", Vec::new())
                    } else {
                        st.files.insert(path.clone(), body);
                        (201, "Created", Vec::new())
                    }
                }
                "GET" => match st.files.get(&path) {
                    Some(b) => (200, "OK", b.clone()),
                    None => (404, "Not Found", Vec::new()),
                },
                "DELETE" => {
                    if st.files.remove(&path).is_some() {
                        (204, "No Content", Vec::new())
                    } else {
                        (404, "Not Found", Vec::new())
                    }
                }
                _ => (405, "Method Not Allowed", Vec::new()),
            }
        };
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            resp_body.len()
        );
        let mut stream = stream;
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&resp_body);
        let _ = stream.flush();
    }

    fn settings_for(server: &MockWebDav, user: &str, pass: &str) -> WebDavSettings {
        WebDavSettings {
            url: server.base_url(),
            username: user.into(),
            password: pass.into(),
            directory: "bifrost_backup".into(),
        }
    }

    #[test]
    fn validation_and_url_building() {
        assert!(validate_url("http://dav.example.org/backup").is_err());
        assert!(validate_url("http://127.0.0.1:8000/dav").is_ok());
        assert_eq!(normalize_directory("  /a/b/ ").unwrap(), "a/b");
        assert_eq!(normalize_directory("").unwrap(), DEFAULT_WEBDAV_DIR);
        assert!(normalize_directory("../escape").is_err());
        let wd = WebDavSettings {
            url: "https://dav.example.net/remote/".into(),
            directory: "my backups/2026".into(),
            ..Default::default()
        };
        validate_settings(&wd).unwrap();
        assert_eq!(
            remote_url(&wd, WEBDAV_FILE_NAME).unwrap(),
            "https://dav.example.net/remote/my%20backups/2026/bifrost-backup.json"
        );
        let mut empty = WebDavSettings::default();
        validate_settings_for_save(&empty).unwrap();
        assert!(validate_settings(&empty).is_err());
        empty.url = "ftp://example.net".into();
        assert!(validate_settings(&empty).is_err());
        empty.url = "https://dav.example.net".into();
        empty.password = "secret".into();
        assert!(validate_settings(&empty).is_err());
    }

    #[test]
    fn check_put_get_against_mock_server_and_auth_errors() {
        let server = MockWebDav::start(Some("Basic ZGVtbzpkZW1vLXBhc3M="));
        let wd = settings_for(&server, "demo", "demo-pass");
        check_connection(&wd).unwrap();
        let left: Vec<String> = {
            let st = server.state.lock().unwrap();
            st.files.keys().cloned().collect()
        };
        assert!(left.is_empty(), "probe file must be deleted");
        {
            let st = server.state.lock().unwrap();
            assert!(st.dirs.iter().any(|d| d.starts_with("/dav/bifrost_backup")));
            assert!(st.requests.iter().any(|(m, _)| m == "MKCOL"));
        }

        put_backup(&wd, "{\"hello\":\"world\"}").unwrap();
        let text = get_backup(&wd).unwrap();
        assert_eq!(text, "{\"hello\":\"world\"}");
        {
            let st = server.state.lock().unwrap();
            assert!(
                st.files
                    .contains_key("/dav/bifrost_backup/bifrost-backup.json")
            );
        }

        // Wrong password -> HTTP 401, and the password never appears in the error.
        let bad = settings_for(&server, "demo", "wrong-pass");
        let err = check_connection(&bad).unwrap_err();
        assert!(err.contains("401"), "err: {err}");
        assert!(!err.contains("wrong-pass"));
        assert!(!err.contains("demo-pass"));
        let err = get_backup(&bad).unwrap_err();
        assert!(!err.contains("wrong-pass"));
    }
}
