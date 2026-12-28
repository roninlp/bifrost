//! Integration tests for the non-blocking Backend + Engine flows.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bifrost_core::{
    Backend, DelayState, EngineStatus, PersistedState, Profile, Protocol, Settings, SubKind,
    Subscription, Wake, is_connectable, parse_link, save_state, sing_box_supported, xray_required,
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
                        let ua = req.lines().find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            if k.trim().eq_ignore_ascii_case("user-agent") {
                                Some(v.trim().to_string())
                            } else {
                                None
                            }
                        });
                        let resp = {
                            let mut guard = state2.lock().unwrap();
                            guard.requests += 1;
                            guard.last_ua = ua;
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
    assert!(matches!(
        backend.snapshot().engine,
        EngineStatus::Starting { .. }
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
    let state = PersistedState {
        version: 1,
        subscriptions: vec![old_sub],
        profiles: vec![],
        settings: Settings {
            auto_update_hours: 1,
            ..Settings::default()
        },
        active_id: None,
        selected_id: None,
    };
    save_state(&cfg, &state).unwrap();
    let (wake, _) = wake_counter();
    let backend = Backend::load(cfg, wake);
    let ok = wait_until(Duration::from_secs(6), || {
        let s = backend.snapshot();
        s.profiles.len() == 4 && s.busy.refreshing_subs.is_empty()
    });
    assert!(ok, "scheduler should refresh due subscription promptly");
    let snap = backend.snapshot();
    // Scheduler refreshes never rename an existing subscription.
    assert_eq!(snap.subscriptions[0].name, "Auto");
    assert!(snap.subscriptions[0].updated_at.unwrap() > bifrost_core::now_unix() - 60);
    backend.shutdown();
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
