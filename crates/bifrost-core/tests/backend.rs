//! Integration tests for the non-blocking Backend + Engine flows.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bifrost_core::{
    Backend, CoreChoice, DelayState, DnsSettings, EngineStatus, FragmentSettings, GrpcSettings,
    HappyEyeballsSettings, HysteriaSettings, KcpSettings, MuxSettings, PersistedState,
    PolicyGroupKind, Profile, Protocol, ReorderAction, Settings, SniffingSettings, SubFetchOptions,
    SubKind, Subscription, SubscriptionRefreshOptions, TransportOverrides, Wake,
    fetch_subscription_with_options, is_connectable, parse_link, save_state, sing_box_supported,
    xray_required,
};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Helpers

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bifrost-backend-test-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn wake_counter() -> (Wake, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits2 = hits.clone();
    let wake: Wake = Arc::new(move || {
        hits2.fetch_add(1, Ordering::SeqCst);
    });
    (wake, hits)
}

fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut cond: F) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn b64(s: &str) -> String {
    STANDARD.encode(s.as_bytes())
}

const UUID: &str = "11111111-2222-3333-4444-555555555555";
const UUID2: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

fn vless_link(host: &str, port: u16, remarks: &str) -> String {
    format!(
        "vless://{UUID}@{host}:{port}?encryption=none&security=tls&sni={host}&type=ws&path=%2Fws#{remarks}"
    )
}

fn trojan_link(host: &str, port: u16, remarks: &str) -> String {
    format!("trojan://trojan-pass@{host}:{port}?security=tls&sni={host}#{remarks}")
}

fn ss_link(host: &str, port: u16, remarks: &str) -> String {
    let userinfo = b64("aes-256-gcm:ss-pass");
    format!("ss://{userinfo}@{host}:{port}#{remarks}")
}

fn vmess_link(host: &str, port: u16, remarks: &str) -> String {
    let json = serde_json::json!({
        "v": "2",
        "ps": remarks,
        "add": host,
        "port": port.to_string(),
        "id": UUID2,
        "aid": "0",
        "scy": "auto",
        "net": "ws",
        "type": "none",
        "host": host,
        "path": "/vmess",
        "tls": "tls",
        "sni": host
    })
    .to_string();
    format!("vmess://{}", STANDARD.encode(json.as_bytes()))
}

fn sample_links() -> String {
    [
        vless_link("alpha.example.net", 443, "Alpha"),
        trojan_link("beta.example.net", 443, "Beta"),
        ss_link("gamma.example.net", 8388, "Gamma"),
        vmess_link("delta.example.net", 443, "Delta"),
    ]
    .join("\n")
}

#[derive(Clone)]
struct ServerResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Default)]
struct ServerState {
    response: Option<ServerResponse>,
    last_ua: Option<String>,
    last_request_line: Option<String>,
    last_headers: Vec<(String, String)>,
    requests: usize,
}

struct MiniServer {
    addr: SocketAddr,
    state: Arc<Mutex<ServerState>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MiniServer {
    fn start(response: ServerResponse) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(ServerState {
            response: Some(response),
            last_ua: None,
            last_request_line: None,
            last_headers: Vec::new(),
            requests: 0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let state2 = state.clone();
        let stop2 = stop.clone();
        let handle = thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            match stream.read(&mut tmp) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&tmp[..n]);
                                    if buf.windows(4).any(|w| w == b"\r\n\r\n")
                                        || buf.len() > 16_384
                                    {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let req = String::from_utf8_lossy(&buf).into_owned();
                        let request_line = req.lines().next().unwrap_or("").trim().to_string();
                        let parsed_headers: Vec<(String, String)> = req
                            .lines()
                            .skip(1)
                            .take_while(|l| !l.trim().is_empty())
                            .filter_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                Some((k.trim().to_ascii_lowercase(), v.trim().to_string()))
                            })
                            .collect();
                        let ua = parsed_headers
                            .iter()
                            .find(|(k, _)| k == "user-agent")
                            .map(|(_, v)| v.clone());
                        let resp = {
                            let mut guard = state2.lock().unwrap();
                            guard.requests += 1;
                            guard.last_ua = ua;
                            guard.last_request_line = Some(request_line);
                            guard.last_headers = parsed_headers;
                            guard.response.clone()
                        };
                        if let Some(resp) = resp {
                            let reason = match resp.status {
                                200 => "OK",
                                404 => "Not Found",
                                500 => "Internal Server Error",
                                _ => "Status",
                            };
                            let mut out = format!(
                                "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                                resp.status,
                                reason,
                                resp.body.len()
                            );
                            for (k, v) in &resp.headers {
                                out.push_str(&format!("{k}: {v}\r\n"));
                            }
                            out.push_str("\r\n");
                            out.push_str(&resp.body);
                            let _ = stream.write_all(out.as_bytes());
                            let _ = stream.flush();
                        }
                    }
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

    fn url(&self) -> String {
        format!("http://{}/sub.txt", self.addr)
    }

    fn set_response(&self, response: ServerResponse) {
        self.state.lock().unwrap().response = Some(response);
    }

    fn requests(&self) -> usize {
        self.state.lock().unwrap().requests
    }

    fn last_ua(&self) -> Option<String> {
        self.state.lock().unwrap().last_ua.clone()
    }

    fn last_request_line(&self) -> Option<String> {
        self.state.lock().unwrap().last_request_line.clone()
    }

    fn header(&self, name: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .last_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }
}

impl Drop for MiniServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn sub_response(links: &str) -> ServerResponse {
    ServerResponse {
        status: 200,
        headers: vec![
            (
                "subscription-userinfo".into(),
                "upload=100; download=250; total=1000; expire=1900000000".into(),
            ),
            (
                "profile-title".into(),
                format!("base64:{}", b64("Demo Sub")),
            ),
            ("profile-update-interval".into(), "12".into()),
        ],
        body: b64(links),
    }
}

fn free_port() -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    l.local_addr().unwrap().port()
}

// ---------------------------------------------------------------------------
// Unit tests

#[test]
fn subscription_fetch_refresh_error_and_duplicate() {
    let dir = TestDir::new("subs");
    let (wake, hits) = wake_counter();
    let backend = Backend::load(dir.path.join("cfg"), wake);
    let initial_rev = backend.revision();
    assert!(hits.load(Ordering::SeqCst) == 0 || initial_rev == 0);

    // Custom UA flows into the fetch request.
    let settings = Settings {
        sub_user_agent: "BifrostTest/1.0".into(),
        ..Settings::default()
    };
    backend.update_settings(settings);
    assert_eq!(
        backend.snapshot().settings.sub_user_agent,
        "BifrostTest/1.0"
    );

    let server = MiniServer::start(sub_response(&sample_links()));
    backend.add_subscription(server.url(), None);
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        !s.profiles.is_empty() && !s.busy.refreshing_subs.contains(&s.subscriptions[0].id)
    });
    assert!(ok, "subscription profiles did not arrive in time");
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 1);
    let sub = &snap.subscriptions[0];
    assert_eq!(sub.kind, SubKind::Remote);
    assert_eq!(
        sub.name, "Demo Sub",
        "suggested name should rename placeholder"
    );
    assert_eq!(sub.url, server.url());
    assert!(sub.updated_at.is_some());
    assert!(sub.last_error.is_none());
    assert_eq!(sub.update_interval_hours, Some(12));
    let usage = sub.usage.expect("usage header parsed");
    assert_eq!(usage.upload, 100);
    assert_eq!(usage.download, 250);
    assert_eq!(usage.total, 1000);
    assert_eq!(usage.expire, Some(1_900_000_000));
    assert_eq!(snap.profiles.len(), 4);
    assert!(
        snap.profiles
            .iter()
            .all(|p| p.sub_id.as_deref() == Some(sub.id.as_str()))
    );
    assert!(snap.profiles.iter().all(|p| !p.id.is_empty()));
    let unique_ids: std::collections::HashSet<_> =
        snap.profiles.iter().map(|p| p.id.clone()).collect();
    assert_eq!(unique_ids.len(), 4);
    assert!(snap.count_for_sub(&sub.id) == 4);
    assert!(
        snap.notices
            .iter()
            .any(|n| n.text == "Updated Demo Sub — 4 connections")
    );
    assert!(backend.revision() > initial_rev);
    assert!(hits.load(Ordering::SeqCst) > 0);
    assert_eq!(server.last_ua().as_deref(), Some("BifrostTest/1.0"));
    let updated_at = sub.updated_at;
    let first_requests = server.requests();

    // Adding the same URL again refreshes instead of duplicating.
    let two_links = [
        vless_link("alpha.example.net", 443, "Alpha"),
        trojan_link("beta.example.net", 443, "Beta"),
    ]
    .join("\n");
    server.set_response(sub_response(&two_links));
    backend.add_subscription(server.url(), Some("Ignored Custom Name".into()));
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.profiles.len() == 2 && s.busy.refreshing_subs.is_empty()
    });
    assert!(ok, "duplicate add should refresh and replace profiles");
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 1);
    assert_eq!(snap.subscriptions[0].name, "Demo Sub");
    assert!(snap.notices.iter().any(
        |n| n.kind == bifrost_core::NoticeKind::Info && n.text == "Already added — refreshing"
    ));
    assert_eq!(snap.profiles.len(), 2);
    assert!(server.requests() > first_requests);
    let updated_at_2 = snap.subscriptions[0].updated_at;

    // Active profile is remapped across refresh by dedupe key.
    let alpha_id = snap
        .profiles
        .iter()
        .find(|p| p.remarks == "Alpha")
        .unwrap()
        .id
        .clone();
    // Not connecting (no core process needed) — just verify selected state persists.
    backend.select_profile(Some(&alpha_id));
    assert_eq!(
        backend.snapshot().selected_id.as_deref(),
        Some(alpha_id.as_str())
    );

    // Error path (404) keeps old profiles and updated_at, sets last_error.
    server.set_response(ServerResponse {
        status: 404,
        headers: vec![],
        body: "not found".into(),
    });
    let sub_id = backend.snapshot().subscriptions[0].id.clone();
    backend.refresh_subscription(&sub_id);
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.subscriptions[0].last_error.is_some() && s.busy.refreshing_subs.is_empty()
    });
    assert!(ok, "404 should set last_error");
    let snap = backend.snapshot();
    assert_eq!(snap.profiles.len(), 2, "old profiles kept on fetch failure");
    assert_eq!(snap.subscriptions[0].updated_at, updated_at_2);
    assert!(
        snap.subscriptions[0]
            .last_error
            .as_deref()
            .unwrap()
            .contains("404")
    );
    assert!(snap.notices.iter().any(|n| {
        n.kind == bifrost_core::NoticeKind::Error && n.text.starts_with("Failed to update Demo Sub")
    }));
    assert!(updated_at.is_some());

    // Invalid URL is rejected synchronously with an Error notice.
    backend.add_subscription("ftp://example.com/sub".into(), None);
    assert_eq!(backend.snapshot().subscriptions.len(), 1);
    assert!(
        backend
            .snapshot()
            .notices
            .iter()
            .any(|n| n.kind == bifrost_core::NoticeKind::Error
                && n.text.contains("Invalid subscription URL"))
    );

    // Notice list is capped at 12 and ids increase.
    for i in 0..15 {
        backend.add_subscription(format!("not a url {i}"), None);
    }
    let snap = backend.snapshot();
    assert!(snap.notices.len() <= 12);
    let ids: Vec<u64> = snap.notices.iter().map(|n| n.id).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
    let last_id = *ids.last().unwrap();
    backend.dismiss_notice(last_id);
    assert!(backend.snapshot().notices.iter().all(|n| n.id != last_id));

    // Local groups can't be refreshed.
    backend.import_links(
        &ss_link("local.example.net", 8388, "LocalSS"),
        Some("LocalOnly"),
    );
    let local_id = backend
        .snapshot()
        .subscriptions
        .iter()
        .find(|s| s.kind == SubKind::Local)
        .unwrap()
        .id
        .clone();
    backend.refresh_subscription(&local_id);
    assert!(
        backend
            .snapshot()
            .notices
            .iter()
            .any(|n| n.text == "Local groups can't be refreshed")
    );

    backend.shutdown();
}

#[test]
fn import_links_groups_dedupes_and_mutations_persist() {
    let dir = TestDir::new("import");
    let cfg_dir = dir.path.join("cfg");
    let (wake, _hits) = wake_counter();
    let backend = Backend::load(cfg_dir.clone(), wake);

    // 4 links where one is a duplicate of another.
    let mut text = sample_links();
    text.push('\n');
    text.push_str(&trojan_link("beta.example.net", 443, "Beta Duplicate"));
    backend.import_links(&text, None);
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 1);
    assert_eq!(snap.subscriptions[0].name, "Manual");
    assert_eq!(snap.subscriptions[0].kind, SubKind::Local);
    assert_eq!(snap.profiles.len(), 4);
    assert!(
        snap.notices
            .iter()
            .any(|n| n.text == "Imported 4 links into Manual (1 duplicates skipped)")
    );
    let manual_id = snap.subscriptions[0].id.clone();
    assert_eq!(snap.count_for_sub(&manual_id), 4);
    assert_eq!(snap.unassigned_count(), 0);

    // Re-importing the same links into a new group imports nothing and does
    // not leave an empty group behind.
    backend.import_links(&text, Some("Work"));
    let snap = backend.snapshot();
    assert_eq!(
        snap.subscriptions.len(),
        1,
        "empty new group must not be created"
    );
    assert!(snap.notices.iter().any(|n| {
        n.kind == bifrost_core::NoticeKind::Error
            && n.text == "No new connections imported (5 duplicates skipped)"
    }));

    // Add one genuinely new link into "Work".
    let new_link = ss_link("work.example.net", 8388, "WorkSS");
    backend.import_links(&new_link, Some("Work"));
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 2);
    let work = snap
        .subscriptions
        .iter()
        .find(|s| s.name == "Work")
        .unwrap()
        .clone();
    assert_eq!(work.kind, SubKind::Local);
    assert_eq!(snap.count_for_sub(&work.id), 1);
    assert_eq!(snap.profiles.len(), 5);

    // No valid links -> Error notice.
    backend.import_links("garbage\nmore garbage", None);
    assert!(
        backend
            .snapshot()
            .notices
            .iter()
            .any(|n| n.text == "No valid links found (2 skipped)")
    );

    // Selection updates immediately and persists.
    let alpha = snap.profiles.iter().find(|p| p.remarks == "Alpha").unwrap();
    let alpha_id = alpha.id.clone();
    let rev_before = backend.revision();
    backend.select_profile(Some(&alpha_id));
    assert!(backend.revision() > rev_before);
    assert_eq!(
        backend.snapshot().selected_id.as_deref(),
        Some(alpha_id.as_str())
    );

    // copy_link returns the raw link for imported profiles.
    let copied = backend.copy_link(&alpha_id).unwrap();
    assert!(copied.starts_with("vless://"));
    assert!(parse_link(&copied).is_ok());
    assert!(backend.copy_link("missing-id").is_none());

    // Delete a profile clears selection.
    backend.delete_profile(&alpha_id);
    let snap = backend.snapshot();
    assert!(snap.profile(&alpha_id).is_none());
    assert!(snap.selected_id.is_none());
    assert_eq!(snap.profiles.len(), 4);

    // Rename and remove a subscription (removes its profiles + notice).
    backend.rename_subscription(&work.id, "  Work Renamed  ");
    assert_eq!(
        backend
            .snapshot()
            .subscriptions
            .iter()
            .find(|s| s.id == work.id)
            .unwrap()
            .name,
        "Work Renamed"
    );
    let before_remove = backend.snapshot().profiles.len();
    backend.remove_subscription(&work.id);
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 1);
    assert_eq!(snap.profiles.len(), before_remove - 1);
    assert!(
        snap.notices
            .iter()
            .any(|n| n.text == "Removed Work Renamed")
    );

    // Settings are sanitized synchronously, persisted and reloaded.
    let bad = Settings {
        mixed_port: 0,
        api_port: 0,
        test_timeout_ms: 5,
        test_url: "   ".into(),
        sub_user_agent: "  ".into(),
        sing_box_path: "  /tmp/core  ".into(),
        auto_update_hours: 0,
        ..Settings::default()
    };
    backend.update_settings(bad);
    let s = backend.snapshot().settings;
    assert_eq!(s.mixed_port, 20808);
    assert_eq!(s.api_port, 20809);
    assert_eq!(s.test_timeout_ms, 500);
    assert_eq!(s.test_url, "https://www.gstatic.com/generate_204");
    assert_eq!(s.sub_user_agent, "v2rayN/7.25.6");
    assert_eq!(s.sing_box_path, "/tmp/core");

    let mut equal_ports = s.clone();
    equal_ports.mixed_port = 21000;
    equal_ports.api_port = 21000;
    equal_ports.test_timeout_ms = 999_999;
    equal_ports.auto_update_hours = 0;
    backend.update_settings(equal_ports);
    let s2 = backend.snapshot().settings;
    assert_ne!(s2.mixed_port, s2.api_port);
    assert_eq!(s2.test_timeout_ms, 60_000);

    backend.shutdown();

    // A fresh backend sees the persisted profiles, subscriptions and settings.
    let (wake2, _) = wake_counter();
    let reloaded = Backend::load(cfg_dir.clone(), wake2);
    let snap2 = reloaded.snapshot();
    assert_eq!(snap2.subscriptions.len(), 1);
    assert_eq!(snap2.subscriptions[0].name, "Manual");
    assert_eq!(snap2.profiles.len(), 3);
    assert_eq!(snap2.settings.mixed_port, 21000);
    assert_eq!(snap2.settings.test_timeout_ms, 60_000);
    assert!(snap2.engine == EngineStatus::Stopped);
    reloaded.shutdown();
}

#[test]
fn copy_link_formats_supported_protocols_without_raw_link() {
    let dir = TestDir::new("copy");
    let cfg = dir.path.join("cfg");
    let mut profiles = Vec::new();
    let mut add = |p: Profile| {
        let mut p = p.with_id();
        p.raw_link = None;
        profiles.push(p);
    };
    add(Profile {
        protocol: Protocol::Vless,
        address: "v.example.net".into(),
        port: 443,
        uuid: Some(UUID.into()),
        encryption: Some("none".into()),
        network: "ws".into(),
        path: Some("/ws".into()),
        host: Some("cdn.example.net".into()),
        tls: bifrost_core::TlsMode::Reality,
        sni: Some("www.example.com".into()),
        public_key: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into()),
        short_id: Some("0123".into()),
        flow: Some("xtls-rprx-vision".into()),
        remarks: "VLESS Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Vmess,
        address: "vm.example.net".into(),
        port: 443,
        uuid: Some(UUID2.into()),
        encryption: Some("auto".into()),
        network: "grpc".into(),
        service_name: Some("svc".into()),
        tls: bifrost_core::TlsMode::Tls,
        sni: Some("vm.example.net".into()),
        remarks: "VMess Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Trojan,
        address: "tr.example.net".into(),
        port: 443,
        password: Some("p@ss word".into()),
        tls: bifrost_core::TlsMode::Tls,
        sni: Some("tr.example.net".into()),
        remarks: "Trojan Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Shadowsocks,
        address: "ss.example.net".into(),
        port: 8388,
        method: Some("aes-256-gcm".into()),
        password: Some("secret".into()),
        plugin: Some("obfs-local".into()),
        plugin_opts: Some("obfs=http;obfs-host=cdn.example.net".into()),
        remarks: "SS Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Hysteria2,
        address: "hy.example.net".into(),
        port: 443,
        password: Some("hy-secret".into()),
        tls: bifrost_core::TlsMode::Tls,
        sni: Some("hy.example.net".into()),
        obfs: Some("salamander".into()),
        obfs_password: Some("obfs-secret".into()),
        allow_insecure: true,
        remarks: "Hy2 Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Tuic,
        address: "tu.example.net".into(),
        port: 443,
        uuid: Some(UUID.into()),
        password: Some("tu-secret".into()),
        tls: bifrost_core::TlsMode::Tls,
        sni: Some("tu.example.net".into()),
        congestion_control: Some("bbr".into()),
        udp_relay_mode: Some("native".into()),
        remarks: "TUIC Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::AnyTls,
        address: "any.example.net".into(),
        port: 443,
        password: Some("any-secret".into()),
        tls: bifrost_core::TlsMode::Tls,
        sni: Some("any.example.net".into()),
        remarks: "AnyTLS Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Socks,
        address: "socks.example.net".into(),
        port: 1080,
        username: Some("user".into()),
        password: Some("pass".into()),
        remarks: "SOCKS Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Http,
        address: "http.example.net".into(),
        port: 8443,
        username: Some("user".into()),
        password: Some("pass".into()),
        tls: bifrost_core::TlsMode::Tls,
        sni: Some("http.example.net".into()),
        remarks: "HTTP Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::WireGuard,
        address: "wg.example.net".into(),
        port: 51820,
        private_key: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        peer_public_key: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        local_address: vec!["172.16.0.2/32".into(), "fd00::2/128".into()],
        reserved: vec![1, 2, 3],
        mtu: Some(1420),
        remarks: "WG Node".into(),
        ..Profile::default()
    });
    add(Profile {
        protocol: Protocol::Custom,
        address: "custom.example.net".into(),
        port: 1,
        remarks: "Custom".into(),
        ..Profile::default()
    });
    let state = PersistedState {
        version: 1,
        subscriptions: vec![],
        profiles: profiles.clone(),
        settings: Settings::default(),
        active_id: None,
        selected_id: None,
        policy_groups: vec![],
        stats: Default::default(),
    };
    save_state(&cfg, &state).unwrap();
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);
    for p in &profiles {
        let link = backend.copy_link(&p.id);
        if p.protocol == Protocol::Custom {
            assert!(link.is_none(), "custom protocol has no share link");
            continue;
        }
        let link = link.unwrap_or_else(|| panic!("missing link for {:?}", p.protocol));
        let parsed = parse_link(&link).unwrap_or_else(|e| {
            panic!(
                "copied link for {:?} failed to parse: {e} ({link})",
                p.protocol
            )
        });
        assert_eq!(parsed.protocol, p.protocol, "{link}");
        assert_eq!(parsed.address, p.address, "{link}");
        assert_eq!(parsed.port, p.port, "{link}");
        assert_eq!(parsed.remarks, p.remarks, "{link}");
        match p.protocol {
            Protocol::Vless => {
                assert_eq!(parsed.uuid, p.uuid);
                assert_eq!(parsed.network, "ws");
                assert_eq!(parsed.tls, bifrost_core::TlsMode::Reality);
                assert_eq!(parsed.public_key, p.public_key);
                assert_eq!(parsed.short_id, p.short_id);
                assert_eq!(parsed.flow, p.flow);
            }
            Protocol::Vmess => {
                assert_eq!(parsed.uuid, p.uuid);
                assert_eq!(parsed.network, "grpc");
                assert_eq!(parsed.service_name.as_deref(), Some("svc"));
            }
            Protocol::Trojan => {
                assert_eq!(parsed.password, p.password);
                assert_eq!(parsed.sni, p.sni);
            }
            Protocol::Shadowsocks => {
                assert_eq!(parsed.method, p.method);
                assert_eq!(parsed.password, p.password);
                assert_eq!(parsed.plugin.as_deref(), Some("obfs-local"));
            }
            Protocol::Hysteria2 => {
                assert_eq!(parsed.password, p.password);
                assert_eq!(parsed.obfs.as_deref(), Some("salamander"));
                assert_eq!(parsed.obfs_password, p.obfs_password);
                assert!(parsed.allow_insecure);
            }
            Protocol::Tuic => {
                assert_eq!(parsed.uuid, p.uuid);
                assert_eq!(parsed.password, p.password);
                assert_eq!(parsed.congestion_control.as_deref(), Some("bbr"));
            }
            Protocol::AnyTls => assert_eq!(parsed.password, p.password),
            Protocol::Socks => {
                assert_eq!(parsed.username, p.username);
                assert_eq!(parsed.password, p.password);
            }
            Protocol::Http => {
                assert_eq!(parsed.username, p.username);
                assert_eq!(parsed.password, p.password);
                assert_eq!(parsed.tls, bifrost_core::TlsMode::Tls);
            }
            Protocol::WireGuard => {
                assert_eq!(parsed.private_key, p.private_key);
                assert_eq!(parsed.peer_public_key, p.peer_public_key);
                assert_eq!(parsed.local_address, p.local_address);
                assert_eq!(parsed.reserved, p.reserved);
                assert_eq!(parsed.mtu, p.mtu);
            }
            _ => {}
        }
    }
    // Raw link wins when present.
    let mut with_raw = profiles[1].clone();
    with_raw.id = "raw-win".into();
    with_raw.raw_link = Some("vmess://raw-override".into());
    let mut state2 = state.clone();
    state2.profiles.push(with_raw);
    let cfg_dir2 = backend.config_dir().to_path_buf();
    save_state(&cfg_dir2, &state2).unwrap();
    backend.shutdown();
    let (wake2, _) = wake_counter();
    let backend2 = Backend::load(cfg_dir2, wake2);
    assert_eq!(
        backend2.copy_link("raw-win").as_deref(),
        Some("vmess://raw-override")
    );
    backend2.shutdown();
}

#[test]
fn tcp_and_real_tests_update_delays_without_touching_active() {
    let dir = TestDir::new("delays");
    let cfg = dir.path.join("cfg");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let open_port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            drop(stream);
        }
    });
    let closed_port = free_port();
    let mut profiles = vec![
        Profile {
            protocol: Protocol::Socks,
            address: "127.0.0.1".into(),
            port: open_port,
            remarks: "Open".into(),
            ..Profile::default()
        },
        Profile {
            protocol: Protocol::Socks,
            address: "127.0.0.1".into(),
            port: closed_port,
            remarks: "Closed".into(),
            ..Profile::default()
        },
        Profile {
            protocol: Protocol::Socks,
            address: "invalid host name".into(),
            port: 1080,
            remarks: "BadDNS".into(),
            ..Profile::default()
        },
        Profile {
            protocol: Protocol::Custom,
            address: String::new(),
            port: 1,
            remarks: "Unsupported".into(),
            ..Profile::default()
        },
    ];
    for p in &mut profiles {
        p.assign_id();
    }
    let state = PersistedState {
        version: 1,
        subscriptions: vec![],
        profiles: profiles.clone(),
        settings: Settings {
            test_timeout_ms: 1500,
            ..Settings::default()
        },
        active_id: None,
        selected_id: None,
        policy_groups: vec![],
        stats: Default::default(),
    };
    save_state(&cfg, &state).unwrap();
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);
    let ids: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();

    backend.test_tcp(ids.clone());
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend.snapshot();
        !s.busy.tcp_testing
            && ids.iter().all(|id| {
                matches!(
                    s.delays.get(id),
                    Some(DelayState::Ok { .. } | DelayState::Failed { .. })
                )
            })
    });
    assert!(
        ok,
        "tcp test did not finish: {:?}",
        backend.snapshot().delays
    );
    let snap = backend.snapshot();
    match snap.delays.get(&ids[0]) {
        Some(DelayState::Ok { ms, real }) => {
            assert!(*ms >= 1);
            assert!(!*real);
        }
        other => panic!("expected ok delay for open port, got {other:?}"),
    }
    match snap.delays.get(&ids[1]) {
        Some(DelayState::Failed { message, real }) => {
            assert_eq!(message, "refused");
            assert!(!*real);
        }
        other => panic!("expected refused for closed port, got {other:?}"),
    }
    match snap.delays.get(&ids[2]) {
        Some(DelayState::Failed { message, .. }) => assert_eq!(message, "dns"),
        other => panic!("expected dns failure, got {other:?}"),
    }
    assert!(snap.active_id.is_none());
    assert!(snap.engine == EngineStatus::Stopped);

    // Real test with only an unsupported profile: marked Failed/unsupported
    // synchronously and never becomes busy.
    backend.test_real(vec![ids[3].clone()]);
    let snap = backend.snapshot();
    assert!(!snap.busy.real_testing);
    match snap.delays.get(&ids[3]) {
        Some(DelayState::Failed { message, real }) => {
            assert_eq!(message, "unsupported");
            assert!(*real);
        }
        other => panic!("expected unsupported real delay, got {other:?}"),
    }

    // clear_delays empties the map and bumps revision.
    let rev = backend.revision();
    backend.clear_delays();
    assert!(backend.revision() > rev);
    assert!(backend.snapshot().delays.is_empty());

    // test_all collects all profiles for tcp (including unsupported).
    backend.test_all(false);
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend.snapshot();
        !s.busy.tcp_testing && ids.iter().all(|id| s.delays.contains_key(id))
    });
    assert!(ok);
    backend.shutdown();
}

#[test]
fn connect_reports_missing_core_cleanly_and_handles_disconnect() {
    let dir = TestDir::new("nocore");
    let cfg = dir.path.join("cfg");
    let mut profiles = vec![
        Profile {
            protocol: Protocol::Vless,
            address: "node.example.net".into(),
            port: 443,
            uuid: Some(UUID.into()),
            network: "ws".into(),
            tls: bifrost_core::TlsMode::Tls,
            remarks: "VLESS".into(),
            ..Profile::default()
        },
        Profile {
            protocol: Protocol::Custom,
            address: "custom.example.net".into(),
            port: 1,
            remarks: "Custom".into(),
            ..Profile::default()
        },
    ];
    for p in &mut profiles {
        p.assign_id();
    }
    let state = PersistedState {
        version: 1,
        subscriptions: vec![],
        profiles: profiles.clone(),
        settings: Settings {
            // Explicit missing paths force discovery failure even if system cores exist.
            sing_box_path: "/nonexistent/bifrost/sing-box".into(),
            xray_path: "/nonexistent/bifrost/xray".into(),
            ..Settings::default()
        },
        active_id: None,
        selected_id: None,
        policy_groups: vec![],
        stats: Default::default(),
    };
    save_state(&cfg, &state).unwrap();
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);
    assert!(backend.core_availability().sing_box.is_none());
    assert!(backend.core_availability().xray.is_none());

    // Unsupported profile: immediate Error notice, no active change.
    backend.connect(&profiles[1].id);
    let snap = backend.snapshot();
    assert!(snap.active_id.is_none());
    assert!(snap.engine == EngineStatus::Stopped);
    assert!(snap.notices.iter().any(|n| {
        n.text
            .contains("isn't supported by the bundled cores (unsupported)")
    }));

    // Supported profile but missing binary: Starting -> Failed cleanly.
    backend.connect(&profiles[0].id);
    // The worker can finish before the calling thread takes its first snapshot.
    assert!(matches!(
        backend.snapshot().engine,
        EngineStatus::Starting { .. } | EngineStatus::Failed { .. }
    ));
    let ok = wait_until(Duration::from_secs(5), || {
        matches!(backend.snapshot().engine, EngineStatus::Failed { .. })
    });
    assert!(
        ok,
        "connect worker should fail promptly when core is missing"
    );
    let snap = backend.snapshot();
    match &snap.engine {
        EngineStatus::Failed { message } => {
            assert!(message.contains("sing-box core not found"), "{message}");
        }
        other => panic!("unexpected status {other:?}"),
    }
    assert!(!snap.connected());
    assert!(snap.active_id.as_deref() == Some(profiles[0].id.as_str()));
    assert!(snap.notices.iter().any(|n| {
        n.kind == bifrost_core::NoticeKind::Error && n.text.contains("Could not connect")
    }));

    // Disconnect: returns immediately with Stopped state.
    backend.disconnect();
    let snap = backend.snapshot();
    assert!(snap.active_id.is_none());
    assert!(snap.engine == EngineStatus::Stopped);
    assert!(wait_until(Duration::from_secs(2), || {
        backend
            .snapshot()
            .logs
            .iter()
            .any(|l| l.contains("Disconnected"))
    }));
    backend.shutdown();
}

#[test]
fn import_v2rayn_worker_imports_minimal_fixture() {
    let dir = TestDir::new("v2rayn-import");
    let cfg = dir.path.join("cfg");
    let db_path = dir.path.join("guiNDB.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE SubItem (Id TEXT, Remarks TEXT, Url TEXT, Enabled INTEGER, Sort INTEGER, UpdateTime INTEGER);
            CREATE TABLE ProfileItem (IndexId TEXT, ConfigType INTEGER, Subid TEXT, Remarks TEXT, Address TEXT, Port INTEGER, Password TEXT, ProtoExtra TEXT);
            INSERT INTO SubItem VALUES ('sub1', 'Fixture Sub', 'https://sub.example.net/x', 1, 1, 1700000000);
            INSERT INTO ProfileItem VALUES ('p1', 3, 'sub1', 'Fixture SS', 'ss.example.net', 8388, 'pw', '{"SsMethod":"aes-256-gcm"}');
            "#,
        )
        .unwrap();
    }
    let before = fs::read(&db_path).unwrap();
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);
    backend.import_v2rayn(Some(db_path.clone()));
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        !s.busy.importing && !s.profiles.is_empty()
    });
    assert!(ok, "v2rayN import did not finish");
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 1);
    assert_eq!(snap.profiles.len(), 1);
    assert_eq!(snap.profiles[0].remarks, "Fixture SS");
    let sub = &snap.subscriptions[0];
    assert_eq!(snap.profiles[0].sub_id.as_deref(), Some(sub.id.as_str()));
    assert!(snap.notices.iter().any(|n| {
        n.kind == bifrost_core::NoticeKind::Success
            && n.text == "Imported 1 connections and 1 subscriptions from v2rayN (0 skipped)"
    }));
    assert_eq!(
        fs::read(&db_path).unwrap(),
        before,
        "DB must stay read-only"
    );

    // Missing path -> Error notice and busy cleared.
    backend.import_v2rayn(Some(dir.path.join("missing.db")));
    let ok = wait_until(Duration::from_secs(3), || {
        let s = backend.snapshot();
        !s.busy.importing
            && s.notices.iter().any(|n| {
                n.kind == bifrost_core::NoticeKind::Error && n.text.contains("v2rayN import failed")
            })
    });
    assert!(ok);
    backend.shutdown();
}

#[test]
fn auto_update_scheduler_refreshes_stale_subscription() {
    let dir = TestDir::new("autoupdate");
    let cfg = dir.path.join("cfg");
    let server = MiniServer::start(sub_response(&sample_links()));
    let url = server.url();
    let sub = Subscription::remote("Auto", &url);
    let old_sub = Subscription {
        updated_at: Some(bifrost_core::now_unix() - 7200),
        ..sub
    };
    // A stale but disabled subscription must be skipped by the scheduler.
    let disabled_server = MiniServer::start(sub_response(&sample_links()));
    let disabled_sub = Subscription {
        id: "s-disabled".into(),
        name: "Disabled".into(),
        url: disabled_server.url(),
        enabled: false,
        updated_at: Some(bifrost_core::now_unix() - 7200),
        sort: 1,
        ..Subscription::remote("Disabled", disabled_server.url())
    };
    let disabled_id = disabled_sub.id.clone();
    let state = PersistedState {
        version: 1,
        subscriptions: vec![old_sub, disabled_sub],
        profiles: vec![],
        settings: Settings {
            auto_update_hours: 1,
            ..Settings::default()
        },
        active_id: None,
        selected_id: None,
        policy_groups: vec![],
        stats: Default::default(),
    };
    save_state(&cfg, &state).unwrap();
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend.snapshot();
        s.profiles.len() == 4
            && s.busy.refreshing_subs.is_empty()
            && s.subscriptions
                .iter()
                .any(|x| x.id != disabled_id && x.updated_at.unwrap() > bifrost_core::now_unix() - 60)
    });
    assert!(ok, "scheduler should refresh due subscription promptly");
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        disabled_server.requests(),
        0,
        "disabled subscription must not be refreshed by the scheduler"
    );
    let snap = backend.snapshot();
    // Scheduler refreshes never rename an existing subscription.
    assert_eq!(
        snap.subscriptions.iter().find(|s| s.id != disabled_id).unwrap().name,
        "Auto"
    );
    assert!(snap.subscriptions.iter().find(|s| s.id != disabled_id).unwrap().updated_at.unwrap() > bifrost_core::now_unix() - 60);
    backend.shutdown();
}

#[test]
fn transport_tuning_sanitize_pre_resolve_export_and_override() {
    let dir = TestDir::new("tuning");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);
    let bad = Settings {
        mux: MuxSettings {
            enabled: true,
            xray_concurrency: 0,
            xray_xudp_concurrency: -99,
            xray_xudp_proxy_udp443: "BOGUS".into(),
            singbox_protocol: "bogus".into(),
            singbox_max_connections: 0,
            singbox_padding: true,
        },
        fragment: FragmentSettings {
            enabled: true,
            packets: "".into(),
            lengths: "".into(),
            delays: "".into(),
            max_split: "".into(),
            final_split: true,
        },
        kcp: KcpSettings {
            mtu: 1,
            tti: 0,
            uplink_capacity: 200_000,
            downlink_capacity: 500,
            cwnd_multiplier: 0,
            max_sending_window: 0,
        },
        grpc: GrpcSettings {
            idle_timeout: 0,
            health_check_timeout: 0,
            permit_without_stream: true,
            initial_windows_size: 999_999_999,
        },
        happy_eyeballs: HappyEyeballsSettings {
            enabled: true,
            try_delay_ms: 0,
            prioritize_ipv6: true,
            interleave: 0,
            max_concurrent_try: 0,
        },
        hysteria: HysteriaSettings {
            up_mbps: 50,
            down_mbps: 0,
            hop_interval_secs: 1,
        },
        sniffing: SniffingSettings {
            enabled: true,
            dest_override: vec!["HTTP".into(), "bogus".into(), "tls".into(), "http".into()],
            route_only: true,
        },
        default_fingerprint: " ".into(),
        default_user_agent: " ".into(),
        send_through: "not-an-ip".into(),
        bind_interface: "  lo ".into(),
        pre_resolve_domains: true,
        cache_file_enabled: false,
        ipv6_enabled: false,
        ..Settings::default()
    };
    backend.update_settings(bad);
    let s = backend.snapshot().settings;
    assert_eq!(s.mux.xray_concurrency, 8);
    assert_eq!(s.mux.xray_xudp_concurrency, -1);
    assert_eq!(s.mux.xray_xudp_proxy_udp443, "reject");
    assert_eq!(s.mux.singbox_protocol, "smux");
    assert_eq!(s.mux.singbox_max_connections, 4);
    assert_eq!(s.fragment.packets, "tlshello");
    assert_eq!(s.fragment.lengths, "50-100");
    assert_eq!(s.fragment.delays, "10-20");
    assert_eq!(s.fragment.max_split, "0");
    assert_eq!(s.kcp.mtu, 1350);
    assert_eq!(s.kcp.tti, 50);
    assert_eq!(s.kcp.uplink_capacity, 100_000);
    assert_eq!(s.kcp.downlink_capacity, 500);
    assert_eq!(s.kcp.cwnd_multiplier, 1);
    assert_eq!(s.kcp.max_sending_window, 2_097_152);
    assert_eq!(s.grpc.idle_timeout, 60);
    assert_eq!(s.grpc.health_check_timeout, 20);
    assert_eq!(s.grpc.initial_windows_size, 16_777_216);
    assert_eq!(s.happy_eyeballs.try_delay_ms, 250);
    assert_eq!(s.happy_eyeballs.interleave, 1);
    assert_eq!(s.happy_eyeballs.max_concurrent_try, 4);
    assert_eq!(s.hysteria.up_mbps, 50);
    assert_eq!(s.hysteria.down_mbps, 0);
    assert_eq!(s.hysteria.hop_interval_secs, 30);
    assert_eq!(s.sniffing.dest_override, vec!["http", "tls"]);
    assert_eq!(s.default_fingerprint, "chrome");
    assert!(!s.default_user_agent.is_empty());
    assert!(s.send_through.is_empty());
    assert_eq!(s.bind_interface, "lo");
    assert!(s.pre_resolve_domains);
    assert!(!s.cache_file_enabled);
    assert!(!s.ipv6_enabled);

    // Pre-resolve server domains on import, keeping SNI/Host for the original domain.
    backend.import_links(
        "vless://11111111-2222-3333-4444-555555555555@localhost:443?encryption=none&security=tls&type=ws&path=%2Fws#Local",
        Some("Local"),
    );
    let snap = backend.snapshot();
    assert_eq!(snap.profiles.len(), 1);
    let profile = &snap.profiles[0];
    assert!(profile.address.parse::<std::net::IpAddr>().is_ok());
    assert_eq!(profile.sni.as_deref(), Some("localhost"));
    assert_eq!(profile.host.as_deref(), Some("localhost"));

    let exported: serde_json::Value =
        serde_json::from_str(&backend.full_config(&profile.id).unwrap()).unwrap();
    let out = &exported["outbounds"][0];
    assert_eq!(out["multiplex"]["protocol"], "smux");
    assert_eq!(out["multiplex"]["max_connections"], 4);
    assert_eq!(out["multiplex"]["padding"], true);
    assert_eq!(out["tls"]["fragment"], true);
    assert_eq!(out["tls"]["utls"]["fingerprint"], "chrome");
    assert_eq!(out["transport"]["headers"]["User-Agent"], s.default_user_agent);
    assert_eq!(exported["dns"]["servers"][0]["type"], "local");
    assert!(exported["experimental"].get("cache_file").is_none());
    let rules = exported["route"]["rules"].as_array().unwrap();
    assert_eq!(rules[0]["action"], "route-options");
    assert_eq!(rules[0]["tls_fragment"], true);
    assert_eq!(rules[1]["ip_version"], 6);
    assert_eq!(rules[2]["action"], "sniff");
    assert_eq!(rules[2]["sniffer"], serde_json::json!(["http", "tls"]));

    // Per-profile override.
    let mut mux = MuxSettings::default();
    mux.enabled = true;
    mux.singbox_protocol = "yamux".into();
    mux.singbox_max_connections = 2;
    assert!(backend.set_profile_transport(
        &profile.id,
        Some(TransportOverrides {
            mux: Some(mux),
            ..Default::default()
        }),
    ));
    let over: serde_json::Value =
        serde_json::from_str(&backend.full_config(&profile.id).unwrap()).unwrap();
    assert_eq!(over["outbounds"][0]["multiplex"]["protocol"], "yamux");
    assert_eq!(over["outbounds"][0]["multiplex"]["max_connections"], 2);
    assert!(backend.set_profile_transport(&profile.id, None));

    // Persisted state keeps all new fields and remains loadable.
    backend.shutdown();
    let loaded = bifrost_core::load_state(&cfg);
    assert_eq!(loaded.settings.mux.singbox_padding, true);
    assert_eq!(loaded.settings.sniffing.dest_override, vec!["http", "tls"]);
    assert_eq!(loaded.profiles[0].sni.as_deref(), Some("localhost"));
}

// ---------------------------------------------------------------------------
// Live-gated tests (run explicitly with --ignored)

fn real_sing_box() -> Option<PathBuf> {
    let p = PathBuf::from("/home/ronin/.local/share/v2rayN/bin/sing_box/sing-box");
    p.is_file().then_some(p)
}

fn real_xray() -> Option<PathBuf> {
    let p = PathBuf::from("/home/ronin/.local/share/v2rayN/bin/xray/xray");
    p.is_file().then_some(p)
}

fn real_v2rayn_db() -> Option<PathBuf> {
    let p = PathBuf::from("/home/ronin/.local/share/v2rayN/guiConfigs/guiNDB.db");
    p.is_file().then_some(p)
}

/// True when any process cmdline contains a config path under `run_dir`.
fn process_using_run_dir(run_dir: &Path) -> bool {
    let needle = run_dir.to_string_lossy().into_owned();
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let pid: u32 = match name.parse() {
                Ok(p) => p,
                Err(_) => continue,
            };
            if pid == std::process::id() {
                continue;
            }
            let cmd = match fs::read(format!("/proc/{pid}/cmdline")) {
                Ok(b) => String::from_utf8_lossy(&b).replace('\0', " "),
                Err(_) => continue,
            };
            if cmd.contains(&needle) && (cmd.contains("sing-box") || cmd.contains("xray")) {
                return true;
            }
        }
    }
    false
}

#[test]
fn custom_config_templates_core_mapping_and_policy_groups() {
    let dir = TestDir::new("new-features");
    let (wake, _) = wake_counter();
    let backend = Backend::load(dir.path.join("cfg"), wake);

    // Import two regional nodes and one custom full config.
    let links = format!(
        "{}\n{}",
        vless_link("tokyo.example.net", 443, "Tokyo Edge"),
        vless_link("frankfurt.example.net", 443, "Frankfurt Edge")
    );
    backend.import_links(&links, Some("Manual"));
    let custom_cfg = r#"{
        "outbounds": [
            { "type": "socks", "tag": "proxy", "server": "203.0.113.20", "server_port": 1080 }
        ]
    }"#;
    let custom_id = backend
        .add_custom_profile("Custom SOCKS", custom_cfg, None)
        .expect("custom profile id");
    let snap = backend.snapshot();
    assert_eq!(snap.profiles.len(), 3);
    let custom = snap.profile(&custom_id).unwrap();
    assert_eq!(custom.protocol, Protocol::Custom);
    assert_eq!(
        custom.raw_config.as_deref().map(str::trim),
        Some(custom_cfg.trim())
    );
    let sing_ids: Vec<String> = snap
        .profiles
        .iter()
        .filter(|p| p.protocol == Protocol::Vless)
        .map(|p| p.id.clone())
        .collect();
    assert_eq!(sing_ids.len(), 2);

    // Full config export for a normal sing-box profile contains generated outbounds.
    let cfg_text = backend.full_config(&sing_ids[0]).unwrap();
    let cfg: serde_json::Value = serde_json::from_str(&cfg_text).unwrap();
    assert_eq!(cfg["inbounds"][0]["type"], "mixed");
    assert!(
        cfg["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["type"] == "vless")
    );
    assert_eq!(backend.copy_full_config(&sing_ids[0]).unwrap(), cfg_text);
    let export_path = dir.path.join("out/client.json");
    backend
        .export_full_config_to_file(&sing_ids[0], &export_path)
        .unwrap();
    assert_eq!(
        fs::read_to_string(&export_path).unwrap().trim(),
        cfg_text.trim()
    );

    // Custom full config export keeps the raw config and adds a mixed inbound.
    let custom_text = backend.full_config(&custom_id).unwrap();
    let custom_json: serde_json::Value = serde_json::from_str(&custom_text).unwrap();
    assert_eq!(custom_json["outbounds"][0]["type"], "socks");
    assert_eq!(custom_json["inbounds"][0]["type"], "mixed");
    assert_eq!(custom_json["inbounds"][0]["listen_port"], 20808);

    // Templates merge into generated configs.
    backend.update_settings(Settings {
        sing_box_template: Some(r#"{"log":{"level":"debug"},"dns":{"servers":[]}}"#.into()),
        xray_template: Some(r#"{"routing":{"domainStrategy":"AsIs"}}"#.into()),
        ..Settings::default()
    });
    let with_template: serde_json::Value =
        serde_json::from_str(&backend.full_config(&sing_ids[0]).unwrap()).unwrap();
    assert_eq!(with_template["log"]["level"], "debug");
    assert_eq!(with_template["dns"]["servers"], serde_json::json!([]));

    // Per-protocol core mapping switches export to Xray.
    let mut settings = backend.snapshot().settings.clone();
    settings.set_core_for("vless", CoreChoice::Xray);
    backend.update_settings(settings);
    let xray_cfg: serde_json::Value =
        serde_json::from_str(&backend.full_config(&sing_ids[0]).unwrap()).unwrap();
    assert_eq!(xray_cfg["inbounds"][0]["protocol"], "mixed");
    assert_eq!(xray_cfg["outbounds"][0]["protocol"], "vless");
    assert_eq!(xray_cfg["routing"]["domainStrategy"], "AsIs");

    // Region policy groups can be generated, created and removed.
    let generated = backend.generate_region_groups(PolicyGroupKind::UrlTest, None);
    assert_eq!(generated, 2);
    let snap = backend.snapshot();
    assert_eq!(snap.policy_groups.len(), 2);
    let japan = snap
        .policy_groups
        .iter()
        .find(|g| g.name == "Japan")
        .unwrap();
    assert_eq!(japan.members, vec![sing_ids[0].clone()]);
    let group_id = backend
        .add_policy_group(
            "Manual".into(),
            PolicyGroupKind::Selector,
            vec![sing_ids[0].clone(), "Frankfurt Edge".into()],
        )
        .unwrap();
    let snap = backend.snapshot();
    let created = snap.policy_group(&group_id).unwrap();
    assert_eq!(created.kind, PolicyGroupKind::Selector);
    assert_eq!(created.members.len(), 2);
    backend.delete_policy_group(&group_id);
    assert!(backend.snapshot().policy_group(&group_id).is_none());

    // Proxy chain set/clear validates the target.
    assert!(backend.set_profile_chain(&sing_ids[0], Some(&sing_ids[1])));
    assert_eq!(
        backend
            .snapshot()
            .profile(&sing_ids[0])
            .unwrap()
            .detour
            .as_deref(),
        Some(sing_ids[1].as_str())
    );
    assert!(!backend.set_profile_chain(&sing_ids[0], Some("missing-node")));
    assert!(backend.set_profile_chain(&sing_ids[0], None));
    assert!(
        backend
            .snapshot()
            .profile(&sing_ids[0])
            .unwrap()
            .detour
            .is_none()
    );

    backend.shutdown();
}

#[test]
#[ignore]
fn live_v2rayn_import_real_test_connect_traffic_disconnect() {
    if real_sing_box().is_none() {
        eprintln!("skipping live test: sing-box not found");
        return;
    }
    let Some(db_path) = real_v2rayn_db() else {
        eprintln!("skipping live test: v2rayN DB not found");
        return;
    };
    if real_xray().is_none() {
        eprintln!("note: xray not found; xray branch will assert clean failure");
    }
    let db_before = fs::read(&db_path).unwrap();
    let dir = TestDir::new("live");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);

    // Pick free ports for the live engine (avoid 20808/20809 and v2rayN).
    let mixed = free_port();
    let api = loop {
        let p = free_port();
        if p != mixed {
            break p;
        }
    };
    let settings = Settings {
        mixed_port: mixed,
        api_port: api,
        test_timeout_ms: 4000,
        system_proxy: false,
        ..Settings::default()
    };
    backend.update_settings(settings.clone());

    // (a) read-only import of the real DB.
    backend.import_v2rayn(Some(db_path.clone()));
    let imported = wait_until(Duration::from_secs(15), || {
        !backend.snapshot().busy.importing
    });
    assert!(imported, "import did not complete");
    let snap = backend.snapshot();
    eprintln!(
        "live import: profiles={} subscriptions={} connectable={} busy={}",
        snap.profiles.len(),
        snap.subscriptions.len(),
        snap.profiles.iter().filter(|p| is_connectable(p)).count(),
        snap.busy.importing
    );
    assert!(snap.profiles.len() > 300, "expected >300 imported profiles");
    assert!(
        snap.subscriptions.len() >= 7,
        "expected >=7 imported subscriptions"
    );
    assert_eq!(
        fs::read(&db_path).unwrap(),
        db_before,
        "v2rayN DB must not change"
    );

    // (b) real-delay test on a small spread of sing-box-compatible profiles.
    let mut chosen: Vec<Profile> = Vec::new();
    let mut seen_protocols: Vec<Protocol> = Vec::new();
    for p in snap
        .profiles
        .iter()
        .filter(|p| sing_box_supported(p).is_ok())
    {
        if !seen_protocols.contains(&p.protocol) && chosen.len() < 8 {
            seen_protocols.push(p.protocol);
            chosen.push(p.clone());
        }
    }
    for p in snap
        .profiles
        .iter()
        .filter(|p| sing_box_supported(p).is_ok())
    {
        if chosen.len() >= 10 {
            break;
        }
        if !chosen.iter().any(|c| c.id == p.id) {
            chosen.push(p.clone());
        }
    }
    let ids: Vec<String> = chosen.iter().map(|p| p.id.clone()).collect();
    assert!(!ids.is_empty(), "no sing-box compatible profiles to test");
    backend.test_real(ids.clone());
    let done = wait_until(Duration::from_secs(45), || {
        let s = backend.snapshot();
        let started_or_done = ids
            .iter()
            .all(|id| !matches!(s.delays.get(id), Some(DelayState::Testing) | None));
        started_or_done && !s.busy.real_testing
    });
    let snap = backend.snapshot();
    let mut ok_count = 0usize;
    let mut failed_count = 0usize;
    let mut reachable_ids: Vec<String> = Vec::new();
    for id in &ids {
        match snap.delays.get(id) {
            Some(DelayState::Ok { real: true, .. }) => {
                ok_count += 1;
                reachable_ids.push(id.clone());
            }
            Some(DelayState::Failed { real: true, .. }) => failed_count += 1,
            other => eprintln!("live real test unfinished: {other:?}"),
        }
    }
    eprintln!(
        "live real test: tested={} reachable={} failed={} completed={}",
        ids.len(),
        ok_count,
        failed_count,
        done
    );
    assert!(done, "real test should finish within timeout");
    assert!(ok_count >= 1, "expected at least one reachable node");

    // (c) connect to a node that passed the real test, traffic, disconnect.
    let mut verified_http = false;
    for connect_id in reachable_ids.iter().take(3) {
        backend.connect(connect_id);
        let running = wait_until(Duration::from_secs(15), || {
            matches!(
                backend.snapshot().engine,
                EngineStatus::Running { .. } | EngineStatus::Failed { .. }
            )
        });
        assert!(running, "connect worker should finish");
        let snap = backend.snapshot();
        eprintln!(
            "live connect attempt: engine={:?} active_match={}",
            match &snap.engine {
                EngineStatus::Running { core, .. } => format!("Running({core})"),
                EngineStatus::Failed { .. } => "Failed".to_string(),
                other => format!("{other:?}"),
            },
            snap.active_id.as_deref() == Some(connect_id.as_str())
        );
        if !matches!(snap.engine, EngineStatus::Running { .. }) {
            backend.disconnect();
            wait_until(Duration::from_secs(5), || {
                matches!(backend.snapshot().engine, EngineStatus::Stopped)
                    && !process_using_run_dir(&dir.path.join("cfg/run"))
            });
            continue;
        }
        // HTTP GET through the local mixed proxy, bypassing env proxies.
        let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{mixed}")).unwrap();
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .proxy(proxy)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let status = client
            .get(&settings.test_url)
            .send()
            .map(|r| r.status().as_u16());
        eprintln!("live proxied HTTP status: {status:?}");
        if let Ok(code) = status
            && (code == 200 || code == 204)
        {
            verified_http = true;
            let saw_traffic = wait_until(Duration::from_secs(5), || {
                let s = backend.snapshot();
                s.traffic.total_down > 0 || s.traffic.down_bps > 0 || s.traffic.total_up > 0
            });
            eprintln!("live traffic observed: {saw_traffic}");
            break;
        }
        backend.disconnect();
        wait_until(Duration::from_secs(5), || {
            matches!(backend.snapshot().engine, EngineStatus::Stopped)
        });
    }
    assert!(verified_http, "expected at least one proxied HTTP 200/204");

    // Disconnect and confirm clean shutdown + no child processes.
    backend.disconnect();
    let stopped = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.engine == EngineStatus::Stopped && s.active_id.is_none()
    });
    assert!(stopped, "disconnect should reach Stopped");
    let no_process = wait_until(Duration::from_secs(4), || {
        !process_using_run_dir(&dir.path.join("cfg/run"))
    });
    assert!(no_process, "no sing-box child may remain after disconnect");

    // (d) xray-required profile: either Running(Xray) or Failed with a clean
    // message; either way no orphan process remains.
    let xray_profile = snap
        .profiles
        .iter()
        .find(|p| xray_required(p) && is_connectable(p))
        .cloned();
    if let Some(profile) = xray_profile {
        backend.connect(&profile.id);
        let finished = wait_until(Duration::from_secs(15), || {
            matches!(
                backend.snapshot().engine,
                EngineStatus::Running { .. } | EngineStatus::Failed { .. }
            )
        });
        assert!(finished, "xray connect attempt should finish");
        let s = backend.snapshot();
        match &s.engine {
            EngineStatus::Running { core, .. } => {
                assert_eq!(*core, bifrost_core::CoreKind::Xray);
                eprintln!("live xray connect: Running(Xray)");
            }
            EngineStatus::Failed { message } => {
                assert!(!message.trim().is_empty());
                eprintln!("live xray connect: Failed cleanly (len={})", message.len());
            }
            other => panic!("unexpected xray status {other:?}"),
        }
        backend.disconnect();
        assert!(wait_until(Duration::from_secs(5), || {
            backend.snapshot().engine == EngineStatus::Stopped
        }));
        assert!(
            wait_until(Duration::from_secs(4), || !process_using_run_dir(
                &dir.path.join("cfg/run")
            )),
            "no xray/sing-box child may remain after xray disconnect"
        );
    } else {
        eprintln!("live xray: no xray-required profile present");
    }

    backend.shutdown();
    assert!(
        !process_using_run_dir(&dir.path.join("cfg/run")),
        "no core child may remain after shutdown"
    );
}

// ---------------------------------------------------------------------------
// Routing rules persistence + import
// ---------------------------------------------------------------------------

#[test]
fn routing_settings_persist_sanitize_and_import() {
    use bifrost_core::{RoutingRule, RoutingSettings, export_rules_json, export_rules_text};

    let dir = TestDir::new("routing");
    let (wake, _hits) = wake_counter();
    let backend = Backend::load(dir.path.clone(), wake);

    let mut rule = RoutingRule::new("Direct example", "direct");
    rule.domain_suffix = vec!["domain:example.invalid".into()];
    rule.ports = vec!["80,1000-2000".into(), "99999".into()];
    rule.inbound_tags = vec!["mixed-in,socks2".into()];
    rule.network = "TCP, udp".into();
    rule.id = String::new();

    let mut routing = RoutingSettings::default();
    routing.rules = vec![rule];
    routing.default_outbound = " DIRECT ".into();
    routing.second_port = 20808; // same as mixed port -> cleared
    routing.lan_port = 20898;
    routing.routing_domain_strategy_xray = "ipondemand".into();
    routing.routing_domain_strategy_singbox = "prefer_ipv6".into();
    routing.freedom_domain_strategy_xray = "useipv4".into();
    routing.freedom_domain_strategy_singbox = "ipv4_only".into();
    routing.geo_update_interval_hours = 100_000;
    routing.geo_source_url = "  https://geo.example.invalid/base/  ".into();
    routing.custom_ruleset_path_singbox = "  /tmp/custom.srs  ".into();

    let mut settings = Settings::default();
    settings.mixed_port = 20808;
    settings.routing = routing;
    backend.update_settings(settings);

    let snap = backend.snapshot();
    let r = &snap.settings.routing;
    assert_eq!(r.rules.len(), 1);
    assert!(!r.rules[0].id.is_empty());
    assert_eq!(r.rules[0].domain_suffix, vec!["example.invalid"]);
    assert_eq!(r.rules[0].ports, vec!["80", "1000-2000"]);
    assert_eq!(r.rules[0].inbound_tags, vec!["socks", "socks2"]);
    assert_eq!(r.rules[0].network, "tcp,udp");
    assert_eq!(r.default_outbound, "direct");
    assert_eq!(r.second_port, 0);
    assert_eq!(r.lan_port, 20898);
    assert_eq!(r.routing_domain_strategy_xray, "IPOnDemand");
    assert_eq!(r.routing_domain_strategy_singbox, "prefer_ipv6");
    assert_eq!(r.freedom_domain_strategy_xray, "UseIPv4");
    assert_eq!(r.freedom_domain_strategy_singbox, "ipv4_only");
    assert_eq!(r.geo_update_interval_hours, 8760);
    assert_eq!(r.geo_source_url, "https://geo.example.invalid/base/");
    assert_eq!(r.custom_ruleset_path_singbox, "/tmp/custom.srs");

    // Persisted to disk asynchronously and survives a fresh load.
    let saved = wait_until(Duration::from_secs(3), || {
        let st = bifrost_core::load_state(&dir.path);
        st.settings.routing.rules.len() == 1
            && st.settings.routing.rules[0].inbound_tags == vec!["socks", "socks2"]
    });
    assert!(saved, "routing settings should persist to state.json");

    // Append imported text rules; ids remain unique.
    let text = "outbound=direct | domain_suffix=imported.example | ports=443 | remark=Imported";
    let added = backend.import_routing_rules_text(text, false).unwrap();
    assert_eq!(added, 1);
    let r = backend.snapshot().settings.routing;
    assert_eq!(r.rules.len(), 2);
    assert_ne!(r.rules[0].id, r.rules[1].id);
    assert_eq!(r.rules[1].domain_suffix, vec!["imported.example"]);
    let exported = export_rules_text(&r.rules);
    assert!(exported.contains("domain_suffix=imported.example"));

    // Replace from a local JSON file.
    let rules_file = dir.path.join("rules.json");
    fs::write(
        &rules_file,
        r#"[{"remark":"File rule","domain_full":["file.example"],"outbound":"block"}]"#,
    )
    .unwrap();
    assert_eq!(
        backend
            .import_routing_rules_file(&rules_file, true)
            .unwrap(),
        1
    );
    let r = backend.snapshot().settings.routing;
    assert_eq!(r.rules.len(), 1);
    assert_eq!(r.rules[0].remark, "File rule");
    assert_eq!(r.rules[0].outbound, "block");
    assert!(export_rules_json(&r.rules)
        .unwrap()
        .contains("\"file.example\""));
    assert!(backend.import_routing_rules_text("bad line", false).is_err());

    // update_routing preserves the rest of Settings.
    let mut new_routing = r.clone();
    new_routing.default_outbound = "proxy".into();
    new_routing.rules.clear();
    backend.update_routing(new_routing);
    let snap = backend.snapshot();
    assert_eq!(snap.settings.mixed_port, 20808);
    assert_eq!(snap.settings.routing.default_outbound, "proxy");
    assert!(snap.settings.routing.rules.is_empty());

    backend.shutdown();
}

#[test]
fn dns_settings_persist_sanitize_and_update() {
    let dir = TestDir::new("dns");
    let (wake, _hits) = wake_counter();
    let backend = Backend::load(dir.path.clone(), wake);

    let dns = DnsSettings {
        enabled: true,
        hosts: "  a.example 1.2.3.4  \n\nb.example 5.6.7.8\n".into(),
        direct_dns: "   ".into(),
        remote_dns: " 9.9.9.9 ".into(),
        bootstrap_dns: " ".into(),
        direct_expected_ips: "geoip:CN, 10.0.0.0/8, bogus".into(),
        fakeip_enabled: true,
        fakeip_ipv4_range: "not-a-cidr".into(),
        fakeip_ipv6_range: "bad".into(),
        strategy_freedom: "prefer_ipv4".into(),
        strategy_proxy_dial: "ipv4_only".into(),
        ..DnsSettings::default()
    };
    backend.update_dns(dns);

    let snap = backend.snapshot();
    let d = &snap.settings.dns;
    assert!(d.enabled);
    assert!(d.fakeip_enabled);
    assert_eq!(d.hosts, "a.example 1.2.3.4\nb.example 5.6.7.8");
    assert_eq!(d.direct_dns, "223.5.5.5");
    assert_eq!(d.remote_dns, "9.9.9.9");
    assert_eq!(d.bootstrap_dns, "8.8.8.8");
    assert_eq!(d.direct_expected_ips, "geoip:cn, 10.0.0.0/8");
    assert_eq!(d.fakeip_ipv4_range, "198.18.0.0/15");
    assert_eq!(d.fakeip_ipv6_range, "fc00::/18");
    assert_eq!(d.strategy_freedom, "UseIP");
    assert_eq!(d.strategy_proxy_dial, "UseIPv4");

    let saved = wait_until(Duration::from_secs(3), || {
        let st = bifrost_core::load_state(&dir.path);
        st.settings.dns.enabled
            && st.settings.dns.fakeip_enabled
            && st.settings.dns.hosts == "a.example 1.2.3.4\nb.example 5.6.7.8"
    });
    assert!(saved, "DNS settings should persist to state.json");

    // update_settings also preserves/sanitizes DNS alongside other settings.
    let mut settings = backend.snapshot().settings.clone();
    settings.dns.enabled = false;
    settings.dns.hosts = " c.example 1.1.1.1 ".into();
    backend.update_settings(settings);
    let snap = backend.snapshot();
    assert!(!snap.settings.dns.enabled);
    assert_eq!(snap.settings.dns.hosts, "c.example 1.1.1.1");

    backend.shutdown();
}

#[test]
fn integration_settings_persist_and_sanitize() {
    let dir = TestDir::new("integration-settings");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);

    let mut settings = Settings::default();
    settings.tun = bifrost_core::TunSettings {
        enabled: true,
        integration: "bogus".into(),
        stack: "bogus".into(),
        mtu: 1,
        interface_name: " ".into(),
        ipv4_address: "bad".into(),
        ipv6_address: String::new(),
        icmp_policy: "bogus".into(),
        dns_mode: "bogus".into(),
        route_exclude_addresses: "10.0.0.0/8, bogus".into(),
        auto_route: false,
        auto_redirect: true,
        ..Default::default()
    };
    settings.system_proxy_settings.mode = "weird".into();
    settings.system_proxy_settings.proxy_type = "PAC".into();
    settings.system_proxy_settings.protocol = "socks5".into();
    settings.system_proxy_settings.backend = "gsettings".into();
    settings.system_proxy_settings.exceptions = "*.example.test; *.example.test".into();
    settings.tray.enabled = true;
    settings.tray.hide_on_close = true;
    settings.tray.auto_hide_on_startup = true;
    settings.tray.single_instance = false;
    settings.start_on_boot = false;
    backend.update_settings(settings);

    let s = backend.snapshot().settings;
    assert!(s.tun.enabled);
    assert_eq!(s.tun.integration, "singbox");
    assert_eq!(s.tun.stack, "mixed");
    assert_eq!(s.tun.mtu, 9000);
    assert_eq!(s.tun.interface_name, "bifrost0");
    // Invalid addresses are cleared and the default IPv4 is restored while enabled.
    assert_eq!(s.tun.ipv4_address, "172.19.0.1/30");
    assert_eq!(s.tun.icmp_policy, "auto");
    assert_eq!(s.tun.dns_mode, "hijack");
    assert_eq!(s.tun.route_exclude_addresses, "10.0.0.0/8");
    assert!(!s.tun.auto_redirect);
    assert_eq!(s.system_proxy_settings.mode, "set");
    assert_eq!(s.system_proxy_settings.proxy_type, "pac");
    assert_eq!(s.system_proxy_settings.protocol, "socks");
    assert_eq!(s.system_proxy_settings.backend, "gnome");
    assert_eq!(s.system_proxy_settings.exceptions, "*.example.test");
    assert!(s.tray.enabled);
    assert!(s.tray.hide_on_close);
    assert!(s.tray.auto_hide_on_startup);
    assert!(!s.tray.single_instance);
    assert!(!s.start_on_boot);

    // Saver writes the new fields to state.json (forward/backward compatible JSON).
    let state_path = cfg.join("state.json");
    let persisted = wait_until(Duration::from_secs(5), || {
        fs::read_to_string(&state_path)
            .map(|t| t.contains("\"tun\"") && t.contains("\"tray\"") && t.contains("\"system_proxy_settings\""))
            .unwrap_or(false)
    });
    assert!(persisted, "integration settings were not persisted");
    let loaded = bifrost_core::load_state(&cfg);
    assert!(loaded.settings.tun.enabled);
    assert_eq!(loaded.settings.tun.stack, "mixed");
    assert_eq!(loaded.settings.system_proxy_settings.proxy_type, "pac");
    assert!(loaded.settings.tray.enabled);
    assert!(loaded.settings.tray.hide_on_close);
    // system_proxy remains false (master toggle), so no real system proxy was touched.
    assert!(!loaded.settings.system_proxy);
    backend.shutdown();
}

#[test]
fn manual_profiles_add_edit_all_protocols_and_reload() {
    use bifrost_core::TlsMode;
    let dir = TestDir::new("manual-profiles");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);

    let base = |proto: Protocol, remarks: &str| Profile {
        protocol: proto,
        remarks: remarks.into(),
        address: "203.0.113.10".into(),
        port: 443,
        ..Profile::default()
    };
    let mut profiles = Vec::new();
    let mut p = base(Protocol::Vless, "VLESS manual");
    p.uuid = Some(UUID.into());
    p.network = "ws".into();
    p.path = Some("/ws".into());
    p.tls = TlsMode::Tls;
    p.sni = Some("edge.example.net".into());
    profiles.push(p);
    let mut p = base(Protocol::Vmess, "VMess manual");
    p.uuid = Some(UUID2.into());
    p.encryption = Some("auto".into());
    p.network = "grpc".into();
    p.service_name = Some("svc".into());
    p.tls = TlsMode::Tls;
    profiles.push(p);
    let mut p = base(Protocol::Trojan, "Trojan manual");
    p.password = Some("demo-pass".into());
    p.tls = TlsMode::Tls;
    profiles.push(p);
    let mut p = base(Protocol::Shadowsocks, "SS manual");
    p.method = Some("aes-256-gcm".into());
    p.password = Some("demo-pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Socks, "SOCKS manual");
    p.port = 1080;
    p.username = Some("user".into());
    p.password = Some("pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Http, "HTTP manual");
    p.port = 8080;
    p.username = Some("user".into());
    p.password = Some("pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Hysteria2, "HY2 manual");
    p.password = Some("demo-pass".into());
    p.obfs = Some("salamander".into());
    p.obfs_password = Some("obfs-pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Tuic, "TUIC manual");
    p.uuid = Some(UUID.into());
    p.password = Some("demo-pass".into());
    p.congestion_control = Some("bbr".into());
    profiles.push(p);
    let mut p = base(Protocol::WireGuard, "WG manual");
    p.port = 51820;
    p.private_key = Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into());
    p.peer_public_key = Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into());
    p.local_address = vec!["172.16.0.2/32".into()];
    p.mtu = Some(1420);
    profiles.push(p);
    let mut p = base(Protocol::AnyTls, "AnyTLS manual");
    p.password = Some("demo-pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Naive, "Naive manual");
    p.username = Some("user".into());
    p.password = Some("demo-pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Masque, "MASQUE manual");
    p.username = Some("user".into());
    p.password = Some("demo-pass".into());
    profiles.push(p);
    let mut p = base(Protocol::Custom, "Custom manual");
    p.raw_config = Some(
        r#"{"outbounds":[{"type":"direct","tag":"direct"}],"inbounds":[{"type":"mixed","tag":"in","listen":"127.0.0.1","listen_port":20808}]}"#.into(),
    );
    p.core_choice = Some(CoreChoice::SingBox);
    profiles.push(p);

    let mut ids = Vec::new();
    for profile in profiles {
        let id = backend
            .add_profile(profile)
            .unwrap_or_else(|e| panic!("add failed: {e}"));
        ids.push(id);
    }
    let snap = backend.snapshot();
    assert_eq!(snap.profiles.len(), 13);
    for protocol in [
        Protocol::Vless,
        Protocol::Vmess,
        Protocol::Trojan,
        Protocol::Shadowsocks,
        Protocol::Socks,
        Protocol::Http,
        Protocol::Hysteria2,
        Protocol::Tuic,
        Protocol::WireGuard,
        Protocol::AnyTls,
        Protocol::Naive,
        Protocol::Masque,
        Protocol::Custom,
    ] {
        assert!(
            snap.profiles.iter().any(|p| p.protocol == protocol),
            "missing {protocol:?}"
        );
    }
    assert!(snap.subscriptions.iter().any(|s| s.name == "Manual"));
    assert!(snap.profiles.iter().all(|p| p.sub_id.is_some()));

    // Duplicate add is rejected with a readable error.
    let mut dup = base(Protocol::Vless, "VLESS duplicate");
    dup.uuid = Some(UUID.into());
    dup.network = "ws".into();
    dup.path = Some("/ws".into());
    dup.tls = TlsMode::Tls;
    dup.sni = Some("edge.example.net".into());
    assert!(backend.add_profile(dup).is_err());

    // Edit keeps the id stable, clears raw_link and persists new fields.
    let vless_id = ids[0].clone();
    let mut edited = snap.profiles.iter().find(|p| p.id == vless_id).unwrap().clone();
    edited.remarks = "VLESS edited".into();
    edited.port = 8443;
    edited.raw_link = Some("vless://stale".into());
    assert_eq!(backend.update_profile(edited).unwrap(), vless_id);
    let snap = backend.snapshot();
    let after = snap.profile(&vless_id).unwrap();
    assert_eq!(after.remarks, "VLESS edited");
    assert_eq!(after.port, 8443);
    assert!(after.raw_link.is_none());
    assert_eq!(backend.copy_link(&vless_id).unwrap().contains("8443"), true);

    // Invalid manual profile returns validation error and does not mutate state.
    let mut bad = base(Protocol::Trojan, "Bad");
    bad.port = 0;
    assert!(backend.add_profile(bad).is_err());

    backend.shutdown();
    let persisted = bifrost_core::load_state(&cfg);
    assert_eq!(persisted.profiles.len(), 13);
    let reloaded = persisted.profiles.iter().find(|p| p.id == vless_id).unwrap();
    assert_eq!(reloaded.remarks, "VLESS edited");
    assert_eq!(reloaded.port, 8443);
}

#[test]
fn clone_rename_move_reorder_batch_and_dedupe_options() {
    use bifrost_core::{ReorderAction, TlsMode};
    let dir = TestDir::new("profile-manage");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);

    let mut a = Profile {
        protocol: Protocol::Vless,
        remarks: "Alpha".into(),
        address: "203.0.113.1".into(),
        port: 443,
        uuid: Some(UUID.into()),
        tls: TlsMode::Tls,
        added_at: 100,
        ..Profile::default()
    };
    a.assign_id();
    let mut b = Profile {
        protocol: Protocol::Trojan,
        remarks: "Beta".into(),
        address: "203.0.113.2".into(),
        port: 443,
        password: Some("pw".into()),
        tls: TlsMode::Tls,
        added_at: 150,
        ..Profile::default()
    };
    b.assign_id();
    let mut insecure = Profile {
        protocol: Protocol::Trojan,
        remarks: "Insecure".into(),
        address: "203.0.113.3".into(),
        port: 443,
        password: Some("pw".into()),
        tls: TlsMode::None,
        ..Profile::default()
    };
    insecure.assign_id();

    let a_id = backend.add_profile(a).unwrap();
    let b_id = backend.add_profile(b).unwrap();
    let insecure_id = backend.add_profile(insecure).unwrap();
    assert_eq!(backend.snapshot().profiles.len(), 3);

    // Clone creates a distinct id next to the source and suffix remarks.
    let clone_id = backend.clone_profile(&a_id).unwrap();
    assert_ne!(clone_id, a_id);
    let snap = backend.snapshot();
    let clone = snap.profile(&clone_id).unwrap();
    assert_eq!(clone.remarks, "Alpha (copy)");
    assert_eq!(snap.profiles[1].id, clone_id);

    // Rename edits only remarks.
    assert!(backend.rename_profile(&clone_id, "Alpha renamed"));
    assert_eq!(
        backend.snapshot().profile(&clone_id).unwrap().remarks,
        "Alpha renamed"
    );

    // Move to a local group; create one via import_links.
    backend.import_links(&vless_link("203.0.113.99", 443, "Gamma"), Some("Work"));
    let work_id = backend
        .snapshot()
        .subscriptions
        .iter()
        .find(|s| s.name == "Work")
        .unwrap()
        .id
        .clone();
    assert_eq!(
        backend.move_profiles_to_group(&[clone_id.clone(), b_id.clone()], Some(&work_id)),
        2
    );
    for id in [&clone_id, &b_id] {
        assert_eq!(
            backend.snapshot().profile(id).unwrap().sub_id.as_deref(),
            Some(work_id.as_str())
        );
    }
    assert_eq!(backend.move_profiles_to_group(&[b_id.clone()], None), 1);
    assert!(backend.snapshot().profile(&b_id).unwrap().sub_id.is_none());

    // Reorder within group: Top/Bottom/Up/Down and drag move.
    let order = |b: &Backend| {
        b.snapshot()
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(work_id.as_str()))
            .map(|p| p.id.clone())
            .collect::<Vec<_>>()
    };
    // Clone is the only Work profile now; add another few into Work.
    backend.move_profiles_to_group(&[a_id.clone(), b_id.clone()], Some(&work_id));
    let work_order = order(&backend);
    let last = work_order.last().unwrap().clone();
    backend.reorder_profiles(&[last.clone()], ReorderAction::Up);
    assert_ne!(order(&backend).last().unwrap(), &last);
    backend.reorder_profiles(&[last.clone()], ReorderAction::Top);
    assert_eq!(order(&backend).first().unwrap(), &last);
    backend.reorder_profiles(&[last.clone()], ReorderAction::Bottom);
    assert_eq!(order(&backend).last().unwrap(), &last);
    let first = order(&backend).first().unwrap().clone();
    assert!(backend.move_profile_before(&last, &first));
    assert_eq!(order(&backend).first().unwrap(), &last);

    // Sort by test result uses delays from TCP tests? We can use snapshot delays after
    // manually invoking real test unsupported? Simpler test pure helper already covers sorting;
    // backend sort with no delays still runs stably.
    assert!(backend.sort_profiles_by_delay(Some(&work_id), true) >= 3);

    // Export links and batch delete.
    let links = backend.export_profiles_links(&[a_id.clone(), b_id.clone()]);
    assert_eq!(links.lines().count(), 2);
    assert!(links.contains("vless://"));
    assert!(links.contains("trojan://"));
    let removed = backend.delete_profiles(&[b_id.clone(), "missing".to_string()]);
    assert_eq!(removed, 1);
    assert!(backend.snapshot().profile(&b_id).is_none());

    // Remove insecure profiles.
    assert_eq!(backend.remove_insecure_profiles(), 1);
    assert!(backend.snapshot().profile(&insecure_id).is_none());

    // Dedupe default keeps older entry; switching setting keeps newer.
    let older = Profile {
        protocol: Protocol::Vless,
        remarks: "Older".into(),
        address: "203.0.113.50".into(),
        port: 443,
        uuid: Some(UUID2.into()),
        tls: TlsMode::Tls,
        added_at: 10,
        ..Profile::default()
    };
    let older_id = backend.add_profile(older).unwrap();
    // Inject a newer duplicate with different id via persisted state to simulate older imports.
    backend.shutdown();
    let mut state = bifrost_core::load_state(&cfg);
    let mut older_stored = state
        .profiles
        .iter()
        .find(|p| p.id == older_id)
        .unwrap()
        .clone();
    older_stored.added_at = 10;
    let mut newer = older_stored.clone();
    newer.id = "newer-duplicate".into();
    newer.remarks = "Newer".into();
    newer.added_at = 999;
    state.profiles = vec![older_stored, newer];
    save_state(&cfg, &state).unwrap();
    let (wake2, _) = wake_counter();
    let backend2 = Backend::load(cfg.clone(), wake2);
    assert_eq!(backend2.remove_duplicate_profiles(), 1);
    let snap2 = backend2.snapshot();
    let kept = snap2.profiles.iter().find(|p| p.address == "203.0.113.50").unwrap();
    assert_eq!(kept.id, older_id, "default behaviour keeps older entry");

    // Now same fixture with keep_older_on_dedupe = false keeps newer.
    backend2.shutdown();
    let mut state = bifrost_core::load_state(&cfg);
    let mut older2 = state.profiles.iter().find(|p| p.id == older_id).unwrap().clone();
    older2.added_at = 10;
    let mut newer2 = older2.clone();
    newer2.id = "newer-duplicate".into();
    newer2.remarks = "Newer wins".into();
    newer2.added_at = 999;
    state.profiles = vec![older2, newer2];
    state.settings.keep_older_on_dedupe = false;
    save_state(&cfg, &state).unwrap();
    let (wake3, _) = wake_counter();
    let backend3 = Backend::load(cfg.clone(), wake3);
    assert_eq!(backend3.remove_duplicate_profiles(), 1);
    let left = &backend3.snapshot().profiles;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, "newer-duplicate");
    assert_eq!(left[0].remarks, "Newer wins");
    backend3.shutdown();
}

#[test]
fn stats_clear_and_view_settings_persist() {
    use bifrost_core::{ProfileStats, RowHeight, ViewSettings};
    let dir = TestDir::new("stats-view");
    let cfg = dir.path.join("cfg");
    let mut state = PersistedState::default();
    let profile = Profile {
        id: "pstats".into(),
        protocol: Protocol::Socks,
        address: "203.0.113.7".into(),
        port: 1080,
        remarks: "Stats".into(),
        ..Profile::default()
    };
    state.profiles.push(profile);
    state.stats.insert(
        "pstats".into(),
        ProfileStats {
            up: 1000,
            down: 5000,
            today_up: 100,
            today_down: 200,
            day: bifrost_core::now_unix() / 86_400,
        },
    );
    let mut view = ViewSettings::default();
    view.show_today = true;
    view.show_total = true;
    view.show_ip = true;
    view.hide_ip_column = true;
    view.auto_fit_columns = true;
    view.row_height = RowHeight::Compact;
    view.drag_sort = true;
    view.frozen_columns = 99;
    view.window_width = Some(1400);
    view.window_height = Some(900);
    state.settings.view = view;
    state.settings.stats_enabled = true;
    state.settings.keep_older_on_dedupe = false;
    state.settings.ip_api_url = "https://ip.example.test/json".into();
    save_state(&cfg, &state).unwrap();

    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);
    let snap = backend.snapshot();
    assert_eq!(snap.stats.get("pstats").unwrap().down, 5000);
    assert!(snap.settings.stats_enabled);
    assert_eq!(snap.settings.view.row_height, RowHeight::Compact);
    assert!(snap.settings.view.hide_ip_column);
    assert!(!snap.settings.view.ip_visible());
    assert_eq!(snap.settings.view.frozen_columns, 4, "frozen clamped");
    assert_eq!(snap.settings.view.window_width, Some(1400));

    // update_settings sanitizes an invalid IP API URL back to default.
    let mut settings = snap.settings.clone();
    settings.ip_api_url = "not a url".into();
    settings.view.window_height = Some(10);
    backend.update_settings(settings);
    let s = backend.snapshot().settings;
    assert_eq!(s.ip_api_url, Settings::default().ip_api_url);
    assert_eq!(s.view.window_height, None);
    assert_eq!(s.view.show_today, true);

    // Clear all stats persists.
    backend.clear_all_statistics();
    assert!(backend.snapshot().stats.is_empty());
    backend.shutdown();
    let persisted = bifrost_core::load_state(&cfg);
    assert!(persisted.stats.is_empty());
    assert_eq!(persisted.settings.view.row_height, RowHeight::Compact);
    assert!(!persisted.settings.keep_older_on_dedupe, "explicit setting persisted");
    assert!(Settings::default().keep_older_on_dedupe, "keep older default true");
}

#[test]
fn testing_settings_sanitize_persist_and_unsupported_results() {
    use bifrost_core::{SpeedState, UdpState};
    let dir = TestDir::new("testing-settings");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);

    // Invalid testing values are sanitized to sane defaults / clamped ranges.
    let mut bad = backend.snapshot().settings.clone();
    bad.speed_test_url = "not a url".into();
    bad.speed_test_timeout_ms = 1;
    bad.speed_test_page_size_kb = 0;
    bad.speed_ping_test_url = "ftp://bad".into();
    bad.udp_test_target = "nope".into();
    bad.mixed_concurrency_count = 0;
    bad.real_test_concurrency = 999;
    bad.tcp_test_concurrency = 999;
    bad.test_preset = "weird".into();
    backend.update_settings(bad);
    let got = backend.snapshot().settings;
    assert_eq!(got.speed_test_url, Settings::default().speed_test_url);
    assert_eq!(got.speed_test_timeout_ms, 500);
    assert_eq!(got.speed_test_page_size_kb, 1024);
    assert!(got.speed_ping_test_url.is_empty());
    assert_eq!(got.udp_test_target, Settings::default().udp_test_target);
    assert_eq!(got.mixed_concurrency_count, 10);
    assert_eq!(got.real_test_concurrency, 128);
    assert_eq!(got.tcp_test_concurrency, 128);
    assert_eq!(got.test_preset, "balanced");

    // Valid custom testing settings survive sanitization and persist.
    let mut custom = got.clone();
    custom.speed_test_url = "http://127.0.0.1:9/speed".into();
    custom.speed_test_timeout_ms = 2000;
    custom.speed_test_page_size_kb = 64;
    custom.speed_ping_test_url = "http://127.0.0.1:9/ping".into();
    custom.udp_test_target = "ntp:127.0.0.1:12345".into();
    custom.mixed_concurrency_count = 4;
    custom.real_test_concurrency = 5;
    custom.tcp_test_concurrency = 6;
    custom.test_preset = "custom".into();
    custom.auto_test_after_update = true;
    custom.auto_remove_invalid = true;
    custom.auto_sort_after_test = true;
    custom.remove_invalid_from_results = true;
    backend.update_settings(custom.clone());
    let got = backend.snapshot().settings;
    assert_eq!(got, custom);

    // Unsupported profiles fail speed/UDP tests immediately without spawning cores.
    let mut masque = Profile {
        protocol: Protocol::Masque,
        remarks: "MASQUE test".into(),
        address: "203.0.113.9".into(),
        port: 443,
        username: Some("user".into()),
        password: Some("pass".into()),
        ..Profile::default()
    };
    masque.assign_id();
    let id = backend
        .add_profile(masque)
        .expect("MASQUE profile should be stored");
    backend.test_speed(vec![id.clone()]);
    assert!(wait_until(Duration::from_secs(3), || matches!(
        backend.snapshot().speeds.get(&id),
        Some(SpeedState::Failed { .. })
    )));
    assert!(!backend.snapshot().busy.speed_testing);
    backend.test_udp(vec![id.clone()]);
    assert!(wait_until(Duration::from_secs(3), || matches!(
        backend.snapshot().udp_delays.get(&id),
        Some(UdpState::Failed { .. })
    )));
    assert!(!backend.snapshot().busy.udp_testing);

    let cleared = backend.remove_invalid_results();
    assert_eq!(cleared, 2);
    assert!(!backend.snapshot().speeds.contains_key(&id));
    assert!(!backend.snapshot().udp_delays.contains_key(&id));

    backend.shutdown();
    let persisted = bifrost_core::load_state(&cfg);
    assert_eq!(persisted.settings, custom);
}

#[test]
fn auto_workflow_after_subscription_update() {
    fn workflow_settings(sort: bool, remove_invalid: bool, clear_results: bool) -> Settings {
        Settings {
            auto_test_after_update: true,
            auto_remove_invalid: remove_invalid,
            auto_sort_after_test: sort,
            remove_invalid_from_results: clear_results,
            test_timeout_ms: 500,
            tcp_test_concurrency: 4,
            ..Settings::default()
        }
    }

    let dir = TestDir::new("auto-workflow");
    let port_a = free_port();
    let mut port_b = free_port();
    while port_b == port_a {
        port_b = free_port();
    }
    let links = format!(
        "{}\n{}",
        vless_link("127.0.0.1", port_a, "Zeta"),
        vless_link("127.0.0.1", port_b, "Alpha")
    );
    let server = MiniServer::start(sub_response(&links));

    // Phase A: auto-test after update + auto-sort by result (all failed -> remarks order).
    let cfg_a = dir.path.join("cfg-a");
    let (wake_a, _) = wake_counter();
    let backend_a = Backend::load(cfg_a.clone(), wake_a);
    backend_a.update_settings(workflow_settings(true, false, false));
    backend_a.add_subscription(server.url(), Some("Workflow A".into()));
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend_a.snapshot();
        s.profiles.len() == 2
            && !s.busy.tcp_testing
            && s.profiles
                .iter()
                .all(|p| matches!(s.delays.get(&p.id), Some(DelayState::Failed { .. })))
            && s.notices.iter().any(|n| n.text.contains("TCP test done"))
    });
    assert!(
        ok,
        "auto TCP test did not finish: {:?}",
        backend_a.snapshot().notices
    );
    let snap = backend_a.snapshot();
    assert_eq!(snap.profiles.len(), 2);
    assert_eq!(snap.profiles[0].remarks, "Alpha");
    assert_eq!(snap.profiles[1].remarks, "Zeta");
    assert!(snap
        .notices
        .iter()
        .any(|n| n.text.contains("Auto workflow") && n.text.contains("sorted")));
    backend_a.shutdown();

    // Phase B: auto-remove invalid after the auto test completes.
    let cfg_b = dir.path.join("cfg-b");
    let (wake_b, _) = wake_counter();
    let backend_b = Backend::load(cfg_b, wake_b);
    backend_b.update_settings(workflow_settings(false, true, false));
    backend_b.add_subscription(server.url(), Some("Workflow B".into()));
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend_b.snapshot();
        s.subscriptions.len() == 1
            && s.profiles.is_empty()
            && s.notices
                .iter()
                .any(|n| n.text.contains("Auto workflow") && n.text.contains("removed 2 invalid"))
    });
    assert!(
        ok,
        "auto-remove workflow did not finish: profiles={} notices={:?}",
        backend_b.snapshot().profiles.len(),
        backend_b.snapshot().notices
    );
    let snap = backend_b.snapshot();
    assert_eq!(snap.profiles.len(), 0);
    assert!(snap.subscriptions[0].updated_at.is_some());
    backend_b.shutdown();

    // Phase C: remove invalid entries from result maps after the test batch.
    let cfg_c = dir.path.join("cfg-c");
    let (wake_c, _) = wake_counter();
    let backend_c = Backend::load(cfg_c, wake_c);
    backend_c.update_settings(workflow_settings(false, false, true));
    backend_c.add_subscription(server.url(), Some("Workflow C".into()));
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend_c.snapshot();
        s.profiles.len() == 2
            && !s.busy.tcp_testing
            && !s
                .delays
                .values()
                .any(|d| matches!(d, DelayState::Failed { .. }))
            && s.notices
                .iter()
                .any(|n| n.text.contains("Auto workflow") && n.text.contains("cleared"))
    });
    assert!(
        ok,
        "remove-invalid-results workflow did not finish: delays={:?} notices={:?}",
        backend_c.snapshot().delays,
        backend_c.snapshot().notices
    );
    let snap = backend_c.snapshot();
    assert_eq!(snap.profiles.len(), 2);
    assert!(snap.delays.is_empty());
    backend_c.shutdown();
}

#[test]
fn multi_url_headers_filter_enabled_and_edit_validation() {
    let dir = TestDir::new("multi-subs");
    let (wake, _) = wake_counter();
    let backend = Backend::load(dir.path.join("cfg"), wake);
    let server_a = MiniServer::start(sub_response(&format!(
        "{}\n{}",
        vless_link("alpha.example.net", 443, "Alpha"),
        trojan_link("beta.example.net", 443, "Beta")
    )));
    let server_b = MiniServer::start(sub_response(&ss_link(
        "gamma.example.net",
        8388,
        "Gamma",
    )));

    // Multiple URLs (comma-separated) are fetched and merged.
    backend.add_subscription(
        format!("{},{}", server_a.url(), server_b.url()),
        Some("Multi".into()),
    );
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.profiles.len() == 3
            && s.subscriptions.len() == 1
            && !s.busy.refreshing_subs.contains(&s.subscriptions[0].id)
    });
    assert!(ok, "multi-URL profiles did not arrive in time");
    let snap = backend.snapshot();
    let sub = &snap.subscriptions[0];
    assert_eq!(sub.url, server_a.url());
    assert_eq!(sub.extra_urls, vec![server_b.url()]);
    assert_eq!(sub.all_urls(), vec![server_a.url(), server_b.url()]);
    assert!(server_a.requests() >= 1 && server_b.requests() >= 1);

    // Edit settings: regex filter (include only matching), per-sub UA, extra headers.
    let mut edit = sub.to_edit();
    edit.urls = format!("{}\n{}", server_a.url(), server_b.url());
    edit.filter = "^Alpha$".into();
    edit.user_agent = "SubUA/2.0".into();
    edit.headers_json = r#"{"X-Test":"yes","Accept":"application/yaml"}"#.into();
    edit.memo = "primary note".into();
    edit.pre_resolve_domains = Some(false);
    assert!(backend.update_subscription_settings(&sub.id, edit.clone()).is_ok());
    let requests_a = server_a.requests();
    backend.refresh_subscription(&sub.id);
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.profiles.len() == 1
            && s.profiles[0].remarks == "Alpha"
            && !s.busy.refreshing_subs.contains(&sub.id)
            && server_a.requests() > requests_a
    });
    assert!(ok, "filtered refresh did not settle: {:?}", backend.snapshot().profiles);
    assert_eq!(server_a.last_ua().as_deref(), Some("SubUA/2.0"));
    assert_eq!(server_a.header("x-test").as_deref(), Some("yes"));
    assert_eq!(server_a.header("accept").as_deref(), Some("application/yaml"));
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions[0].memo, "primary note");
    assert_eq!(snap.subscriptions[0].filter, "^Alpha$");
    assert_eq!(snap.subscriptions[0].pre_resolve_domains, Some(false));

    // Extra headers override the User-Agent default (and per-sub UA).
    let mut edit_ua = snap.subscriptions[0].to_edit();
    edit_ua.headers_json = r#"{"User-Agent":"HeaderUA/9"}"#.into();
    assert!(backend.update_subscription_settings(&sub.id, edit_ua).is_ok());
    let before = server_a.requests();
    backend.refresh_subscription(&sub.id);
    let ok = wait_until(Duration::from_secs(5), || {
        server_a.requests() > before
            && !backend.snapshot().busy.refreshing_subs.contains(&sub.id)
    });
    assert!(ok);
    assert_eq!(server_a.last_ua().as_deref(), Some("HeaderUA/9"));

    // Validation errors leave the subscription unchanged.
    let mut bad = backend.snapshot().subscriptions[0].to_edit();
    bad.headers_json = "{not json".into();
    let err = backend.update_subscription_settings(&sub.id, bad).unwrap_err();
    assert!(err.contains("headers"), "unexpected error: {err}");
    let mut bad = backend.snapshot().subscriptions[0].to_edit();
    bad.filter = "(".into();
    let err = backend.update_subscription_settings(&sub.id, bad).unwrap_err();
    assert!(err.contains("regex"), "unexpected error: {err}");
    let mut bad = backend.snapshot().subscriptions[0].to_edit();
    bad.urls = "ftp://example.net/sub".into();
    let err = backend.update_subscription_settings(&sub.id, bad).unwrap_err();
    assert!(err.contains("URL"), "unexpected error: {err}");
    let mut bad = backend.snapshot().subscriptions[0].to_edit();
    bad.convert_target = "bogus".into();
    let err = backend.update_subscription_settings(&sub.id, bad).unwrap_err();
    assert!(err.contains("convert"), "unexpected error: {err}");

    // Disabled subscriptions are skipped by refresh_all; re-enabled they update again.
    let mut disabled = backend.snapshot().subscriptions[0].to_edit();
    disabled.enabled = false;
    assert!(backend.update_subscription_settings(&sub.id, disabled).is_ok());
    let requests_before = server_a.requests() + server_b.requests();
    backend.refresh_all();
    thread::sleep(Duration::from_millis(250));
    assert_eq!(
        server_a.requests() + server_b.requests(),
        requests_before,
        "disabled subscription must not update via refresh_all"
    );
    let mut enabled = backend.snapshot().subscriptions[0].to_edit();
    enabled.enabled = true;
    enabled.filter.clear();
    assert!(backend.update_subscription_settings(&sub.id, enabled).is_ok());
    backend.refresh_all_with(SubscriptionRefreshOptions {
        use_proxy: Some(false),
        group_ids: None,
    });
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.profiles.len() == 3
            && !s.busy.refreshing_subs.contains(&sub.id)
            && server_a.requests() + server_b.requests() > requests_before
    });
    assert!(ok, "re-enabled subscription did not refresh");

    backend.shutdown();
}

#[test]
fn conversion_headers_proxy_plumbing_and_clean_proxy_failure() {
    let dir = TestDir::new("convert-proxy");
    let (wake, _) = wake_counter();
    let backend = Backend::load(dir.path.join("cfg"), wake);
    let source = MiniServer::start(sub_response(&vless_link(
        "alpha.example.net",
        443,
        "Alpha",
    )));
    let conv = MiniServer::start(sub_response(&format!(
        "{}\n{}",
        vless_link("alpha.example.net", 443, "Alpha"),
        trojan_link("beta.example.net", 443, "Beta")
    )));

    // Direct fetch: conversion URL template + target + headers sent to the service.
    let opts = SubFetchOptions {
        user_agent: "UA/1".into(),
        headers_json: r#"{"X-Token":"abc","User-Agent":"Override/2"}"#.into(),
        proxy_url: None,
        convert_url: format!("http://{}/sub?url={{0}}", conv.addr),
        convert_target: "clash".into(),
    };
    let fetched =
        fetch_subscription_with_options("https://origin.example.net/link", &opts).unwrap();
    assert!(!fetched.body.is_empty());
    let line = conv.last_request_line().unwrap();
    assert!(
        line.contains("/sub?url=https%3A%2F%2Forigin.example.net%2Flink&target=clash"),
        "unexpected conversion request: {line}"
    );
    assert_eq!(conv.header("x-token").as_deref(), Some("abc"));
    assert_eq!(conv.last_ua().as_deref(), Some("Override/2"));

    // HTTP proxy plumbing: reqwest sends an absolute URI through the local proxy.
    let proxy = MiniServer::start(sub_response(&vless_link(
        "alpha.example.net",
        443,
        "Alpha",
    )));
    let via_proxy = fetch_subscription_with_options(
        "http://target.example.invalid/sub.txt",
        &SubFetchOptions {
            user_agent: String::new(),
            headers_json: String::new(),
            proxy_url: Some(format!("http://{}", proxy.addr)),
            convert_url: String::new(),
            convert_target: String::new(),
        },
    )
    .unwrap();
    assert!(!via_proxy.body.is_empty());
    let line = proxy.last_request_line().unwrap();
    assert!(
        line.starts_with("GET http://target.example.invalid/sub.txt "),
        "unexpected proxy request line: {line}"
    );

    // Backend fetch path honours convert URL + target from settings/sub edit.
    backend.update_settings(Settings {
        sub_convert_url: format!("http://{}/sub?url={{0}}", conv.addr),
        ..Settings::default()
    });
    backend.add_subscription(source.url(), Some("Converted".into()));
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        !s.profiles.is_empty() && !s.busy.refreshing_subs.contains(&s.subscriptions[0].id)
    });
    assert!(ok);
    let sub_id = backend.snapshot().subscriptions[0].id.clone();
    let mut edit = backend.snapshot().subscriptions[0].to_edit();
    edit.convert_target = "v2ray".into();
    assert!(backend.update_subscription_settings(&sub_id, edit).is_ok());
    let conv_before = conv.requests();
    let source_before = source.requests();
    backend.refresh_subscription(&sub_id);
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        !s.busy.refreshing_subs.contains(&sub_id) && conv.requests() > conv_before
    });
    assert!(ok, "conversion service was not used on refresh");
    assert_eq!(
        source.requests(),
        source_before,
        "source URL should be fetched through the conversion service"
    );
    assert!(conv.last_request_line().unwrap().contains("&target=v2ray"));

    // Update-via-proxy fails cleanly when the engine is not running (no request made).
    let server = MiniServer::start(sub_response(&vless_link(
        "alpha.example.net",
        443,
        "Alpha",
    )));
    backend.add_subscription(server.url(), Some("ProxySub".into()));
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.subscriptions.iter().any(|x| {
            x.name == "ProxySub"
                && x.updated_at.is_some()
                && !s.busy.refreshing_subs.contains(&x.id)
        })
    });
    assert!(ok);
    let proxy_id = backend
        .snapshot()
        .subscriptions
        .iter()
        .find(|s| s.name == "ProxySub")
        .unwrap()
        .id
        .clone();
    backend.update_settings(Settings {
        sub_update_use_proxy: true,
        ..backend.snapshot().settings
    });
    let before = server.requests();
    backend.refresh_subscription(&proxy_id);
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.subscriptions
            .iter()
            .find(|x| x.id == proxy_id)
            .and_then(|x| x.last_error.clone())
            .is_some_and(|e| e.contains("local proxy"))
            && !s.busy.refreshing_subs.contains(&proxy_id)
    });
    assert!(ok, "clean proxy failure not reported: {:?}", backend.snapshot().notices);
    assert_eq!(server.requests(), before, "no direct request when proxy unavailable");
    assert!(backend
        .snapshot()
        .notices
        .iter()
        .any(|n| n.text.contains("Failed to update ProxySub") && n.text.contains("local proxy")));

    // Per-action force-proxy also fails cleanly.
    backend.update_settings(Settings {
        sub_update_use_proxy: false,
        ..backend.snapshot().settings
    });
    let before = server.requests();
    backend.refresh_subscription_with_proxy(&proxy_id, true);
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        s.subscriptions
            .iter()
            .find(|x| x.id == proxy_id)
            .and_then(|x| x.last_error.clone())
            .is_some_and(|e| e.contains("local proxy"))
            && !s.busy.refreshing_subs.contains(&proxy_id)
    });
    assert!(ok);
    assert_eq!(server.requests(), before);

    // Workflow selected groups: only the selected subscription is updated by refresh_all.
    let mut selected_settings = backend.snapshot().settings.clone();
    selected_settings.sub_update_use_proxy = false;
    selected_settings.sub_update_selected_groups = vec![proxy_id.clone()];
    backend.update_settings(selected_settings);
    let conv_before = conv.requests();
    let source_before = source.requests();
    let proxy_before = server.requests();
    backend.refresh_all();
    let ok = wait_until(Duration::from_secs(5), || {
        let s = backend.snapshot();
        server.requests() > proxy_before
            && !s.busy.refreshing_subs.contains(&proxy_id)
            && s.subscriptions
                .iter()
                .find(|x| x.id == proxy_id)
                .and_then(|x| x.last_error.clone())
                .is_none()
    });
    assert!(ok, "selected-group refresh did not update the selected group");
    assert_eq!(conv.requests(), conv_before);
    assert_eq!(source.requests(), source_before);

    backend.shutdown();
}

#[test]
fn subscription_group_reorder_collapse_export_and_persistence() {
    let dir = TestDir::new("group-ops");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);
    backend.import_links(
        &format!(
            "{}\n{}",
            vless_link("alpha.example.net", 443, "Alpha"),
            trojan_link("beta.example.net", 443, "Beta")
        ),
        Some("Group A"),
    );
    backend.import_links(&ss_link("gamma.example.net", 8388, "Gamma"), Some("Group B"));
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.len(), 2);
    let a_id = snap.subscriptions[0].id.clone();
    let b_id = snap.subscriptions[1].id.clone();

    // Reorder Group B to the top; sort fields follow the new order.
    assert_eq!(backend.reorder_subscriptions(&[b_id.clone()], ReorderAction::Top), 1);
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions[0].id, b_id);
    assert_eq!(snap.subscriptions[0].sort, 0);
    assert_eq!(snap.subscriptions[1].id, a_id);
    assert_eq!(snap.subscriptions[1].sort, 1);
    assert_eq!(backend.reorder_subscriptions(&[b_id.clone()], ReorderAction::Down), 1);
    assert_eq!(backend.snapshot().subscriptions[0].id, a_id);

    // Collapse/expand persists on the subscription.
    backend.set_subscription_collapsed(&a_id, true);
    assert!(backend.snapshot().subscriptions[0].collapsed);

    // Group export raw + base64.
    let raw = backend.export_group_links(&a_id, false);
    assert_eq!(raw.lines().count(), 2);
    assert!(raw.lines().all(|l| l.contains("://")));
    let encoded = backend.export_group_links(&a_id, true);
    let decoded = String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap();
    assert_eq!(decoded, raw);

    // Explicit sort via edit moves the group and persists.
    let mut edit = backend
        .snapshot()
        .subscriptions
        .iter()
        .find(|s| s.id == a_id)
        .unwrap()
        .to_edit();
    edit.sort = Some(42);
    edit.memo = "kept".into();
    assert!(backend.update_subscription_settings(&a_id, edit).is_ok());
    let snap = backend.snapshot();
    assert_eq!(snap.subscriptions.last().unwrap().id, a_id);
    assert_eq!(snap.subscriptions.last().unwrap().sort, 42);
    assert_eq!(snap.subscriptions.last().unwrap().memo, "kept");

    backend.shutdown();
    let persisted = bifrost_core::load_state(&cfg);
    assert_eq!(persisted.subscriptions.last().unwrap().id, a_id);
    assert!(persisted.subscriptions.iter().any(|s| s.id == a_id && s.collapsed));
    assert_eq!(persisted.subscriptions.last().unwrap().memo, "kept");
}

#[test]
fn export_formats_backup_restore_webdav_settings_and_reset() {
    let dir = TestDir::new("backup-export");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);
    backend.import_links(
        &format!(
            "{}\n{}",
            vless_link("alpha.example.net", 443, "Alpha"),
            trojan_link("beta.example.net", 443, "Beta")
        ),
        Some("Group A"),
    );
    let snap = backend.snapshot();
    let ids: Vec<String> = snap.profiles.iter().map(|p| p.id.clone()).collect();
    assert_eq!(ids.len(), 2);

    // Export formats: plain links, Base64 list and v2rayN internal URIs.
    let plain = backend.export_profiles_links_with(&ids, false);
    assert_eq!(plain.lines().count(), 2);
    let b64 = backend.export_profiles_links_with(&ids, true);
    let decoded = String::from_utf8(STANDARD.decode(b64).unwrap()).unwrap();
    assert_eq!(decoded, plain);
    let inner = backend.export_profiles_v2rayn_uris(&ids);
    assert_eq!(inner.lines().count(), 2);
    for line in inner.lines() {
        assert!(line.starts_with("v2rayn://"));
        let parsed = bifrost_core::parse_inner_uri(line).unwrap();
        assert_eq!(parsed["ConfigVersion"], 4);
    }

    // Full config export to file still works and is private on Unix.
    let cfg_path = dir.path.join("out").join("config.json");
    backend.export_full_config_to_file(&ids[0], &cfg_path).unwrap();
    let full = backend.full_config(&ids[0]).unwrap();
    assert!(full.contains("\"inbounds\""));
    assert!(fs::read_to_string(&cfg_path).unwrap().contains("\"inbounds\""));

    // Local backup file + validation + restore merge/replace.
    let backup_path = dir.path.join("backups").join("backup.json");
    let info = backend.export_backup_to_file(&backup_path).unwrap();
    assert_eq!(info.summary.profiles, 2);
    assert_eq!(info.summary.subscriptions, 1);
    let summary = backend.validate_backup_file(&backup_path).unwrap();
    assert_eq!(summary.profiles, 2);
    let backup_text = backend.backup_json().unwrap();
    assert!(backup_text.contains("bifrost-backup"));

    // Merge restore is additive and idempotent.
    let merged = backend
        .restore_backup_text(&backup_text, bifrost_core::RestoreMode::Merge)
        .unwrap();
    assert_eq!(merged.profiles_added, 0);
    assert_eq!(merged.profiles_skipped, 2);

    // Delete one profile then merge restore brings it back; replace restores original state.
    backend.delete_profile(&ids[1]);
    assert_eq!(backend.snapshot().profiles.len(), 1);
    let merged = backend
        .restore_backup_text(&backup_text, bifrost_core::RestoreMode::Merge)
        .unwrap();
    assert_eq!(merged.profiles_added, 1);
    assert_eq!(backend.snapshot().profiles.len(), 2);

    // Replace with a modified backup replaces settings too.
    let mut settings = backend.snapshot().settings.clone();
    settings.mixed_port = 21345;
    settings.webdav = bifrost_core::WebDavSettings {
        url: "https://dav.example.net/remote".into(),
        username: " demo ".into(),
        password: "demo-secret".into(),
        directory: " /custom/dir/ ".into(),
    };
    backend.update_settings(settings.clone());
    let snap = backend.snapshot();
    assert_eq!(snap.settings.mixed_port, 21345);
    assert_eq!(snap.settings.webdav.username, "demo");
    assert_eq!(snap.settings.webdav.directory, "custom/dir");
    assert_eq!(snap.settings.webdav.password, "demo-secret");

    let mut replaced = bifrost_core::PersistedState::default();
    replaced.settings.mixed_port = 22345;
    replaced.settings.xray_path = "/untrusted/program".into();
    replaced.settings.system_proxy_settings.custom_script_path = "/untrusted/script".into();
    replaced.settings.updates.auto_check = true;
    let replaced_json = serde_json::to_string(&replaced).unwrap();
    let summary = backend
        .restore_backup_text(&replaced_json, bifrost_core::RestoreMode::Replace)
        .unwrap();
    assert!(summary.settings_replaced);
    assert_eq!(backend.snapshot().settings.mixed_port, 22345);
    assert!(backend.snapshot().profiles.is_empty());
    assert_eq!(
        backend.snapshot().settings.webdav.directory,
        "custom/dir"
    );
    assert_eq!(backend.snapshot().settings.webdav.password, "demo-secret");
    assert_eq!(backend.snapshot().settings.xray_path, settings.xray_path);
    assert_eq!(
        backend.snapshot().settings.system_proxy_settings.custom_script_path,
        settings.system_proxy_settings.custom_script_path
    );
    assert_eq!(backend.snapshot().settings.updates, settings.updates);

    // Invalid backups are rejected without changing state.
    assert!(backend.restore_backup_text("{}", bifrost_core::RestoreMode::Merge).is_err());
    assert!(backend.restore_backup_text("nonsense", bifrost_core::RestoreMode::Merge).is_err());

    // Reset configuration clears profiles/settings and persists defaults.
    backend.import_links(&vless_link("gamma.example.net", 443, "Gamma"), Some("G"));
    assert_eq!(backend.snapshot().profiles.len(), 1);
    backend.update_settings(settings);
    backend.reset_configuration();
    let snap = backend.snapshot();
    assert!(snap.profiles.is_empty());
    assert!(snap.subscriptions.is_empty());
    assert_eq!(snap.settings.mixed_port, 20808);
    assert_eq!(snap.engine, EngineStatus::Stopped);
    backend.shutdown();

    let persisted = bifrost_core::load_state(&cfg);
    assert!(persisted.profiles.is_empty());
    assert!(persisted.subscriptions.is_empty());
    assert_eq!(persisted.settings.mixed_port, 20808);
}

#[test]
fn app_settings_310_sanitize_persist_and_logs_clash_unavailable() {
    let dir = TestDir::new("settings310");
    let cfg = dir.path.join("cfg");
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg.clone(), wake);

    // Log clear action clears app logs and core log file.
    fs::create_dir_all(cfg.join("logs")).unwrap();
    fs::write(cfg.join("logs/core.log"), "secret token=should-not-matter\nline2\n").unwrap();
    backend.refresh_core_log();
    assert!(backend.snapshot().core_log.contains("line2"));
    backend.clear_logs();
    assert!(backend.snapshot().logs.is_empty());
    assert!(backend.snapshot().core_log.is_empty());
    assert_eq!(fs::read_to_string(cfg.join("logs/core.log")).unwrap(), "");

    // Clash views have a clear unavailable state when disconnected.
    backend.refresh_clash_connections();
    assert!(wait_until(Duration::from_secs(3), || {
        backend.snapshot().clash_error.is_some()
    }));
    let err = backend.snapshot().clash_error.unwrap();
    assert!(err.contains("Not connected"), "{err}");
    backend.close_clash_connection("x");
    assert!(wait_until(Duration::from_secs(3), || !backend.snapshot().notices.is_empty()));

    // Invalid new settings are sanitized and valid ones persisted.
    let mut s = backend.snapshot().settings.clone();
    s.log.level = "WARNING".into();
    s.log.to_file = false;
    s.ui.accent = "EMBERT".into(); // invalid -> default
    s.ui.font_family = "IBM Plex Mono".into();
    s.ui.font_scale_percent = 999;
    s.ui.language = "fr".into(); // invalid -> en
    s.hotkeys.global_enabled = true;
    s.hotkeys.bindings.insert("bogus".into(), "Ctrl+Q".into());
    s.hotkeys.bindings.insert("multi_test".into(), "alt+m".into());
    s.updates.app_update_url = "not a url".into();
    s.updates.sing_box_update_url = String::new(); // explicit disable allowed
    s.updates.include_prerelease = true;
    s.clash.connections_interval_ms = 1;
    s.clash.proxies_interval_ms = 999_999;
    s.clash.sort = "bogus".into();
    s.clash.mixin_json = Some("[1,2]".into()); // not an object -> dropped
    s.view.double_click_activate = false;
    backend.update_settings(s.clone());
    let snap = backend.snapshot();
    assert_eq!(snap.settings.log.level, "warn");
    assert!(!snap.settings.log.to_file);
    assert_eq!(snap.settings.ui.accent, "default");
    assert_eq!(snap.settings.ui.font_family, "IBM Plex Mono");
    assert_eq!(snap.settings.ui.font_scale_percent, 140);
    assert_eq!(snap.settings.ui.language, "en");
    assert!(snap.settings.hotkeys.global_enabled);
    assert!(!snap.settings.hotkeys.bindings.contains_key("bogus"));
    assert_eq!(snap.settings.hotkeys.bindings.get("multi_test").map(String::as_str), Some("Alt+M"));
    assert_eq!(snap.settings.updates.app_update_url, bifrost_core::DEFAULT_APP_UPDATE_URL);
    assert_eq!(snap.settings.updates.sing_box_update_url, "");
    assert!(snap.settings.updates.include_prerelease);
    assert_eq!(snap.settings.clash.connections_interval_ms, 250);
    assert_eq!(snap.settings.clash.proxies_interval_ms, 30_000);
    assert_eq!(snap.settings.clash.sort, "host");
    assert_eq!(snap.settings.clash.mixin_json, None);
    assert!(!snap.settings.view.double_click_activate);

    // Valid mixin is kept and survives a backend reload.
    let mut s = backend.snapshot().settings.clone();
    s.ui.accent = "teal".into();
    s.ui.font_scale_percent = 115;
    s.ui.language = "zh-CN".into();
    s.log.level = "debug".into();
    s.log.to_file = true;
    s.clash.mixin_json = Some(r#"{"log":{"timestamp":true}}"#.into());
    s.clash.sort = "traffic".into();
    backend.update_settings(s);
    assert!(wait_until(Duration::from_secs(3), || {
        bifrost_core::load_state(&cfg).settings.ui.accent == "teal"
    }));
    let persisted = bifrost_core::load_state(&cfg);
    assert_eq!(persisted.settings.ui.accent, "teal");
    assert_eq!(persisted.settings.ui.font_scale_percent, 115);
    assert_eq!(persisted.settings.ui.language, "zh-CN");
    assert_eq!(persisted.settings.log.level, "debug");
    assert_eq!(persisted.settings.clash.sort, "traffic");
    assert_eq!(
        persisted.settings.clash.mixin_json.as_deref(),
        Some(r#"{"log":{"timestamp":true}}"#)
    );
    // Old state JSON without the new fields still loads with defaults.
    let mut old = serde_json::to_value(PersistedState::default()).unwrap();
    let obj = old.as_object_mut().unwrap();
    obj.remove("settings");
    obj.insert(
        "settings".into(),
        serde_json::json!({"mixed_port": 20808, "api_port": 20809, "theme": "dark"}),
    );
    let parsed: PersistedState = serde_json::from_value(old).unwrap();
    assert_eq!(parsed.settings.log.level, "warn");
    assert!(parsed.settings.log.to_file);
    assert_eq!(parsed.settings.ui.accent, "default");
    assert_eq!(parsed.settings.ui.font_family, "Inter");
    assert_eq!(parsed.settings.ui.font_scale_percent, 100);
    assert_eq!(parsed.settings.ui.language, "en");
    assert!(!parsed.settings.hotkeys.global_enabled);
    assert_eq!(parsed.settings.clash.connections_interval_ms, 1000);
    assert!(parsed.settings.view.double_click_activate);
    backend.shutdown();
}
