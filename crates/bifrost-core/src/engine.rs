//! Core process supervision: sing-box pool engine and single-profile Xray engine.
//!
//! Every runtime file (configs + `core.log`) lives under the config directory
//! passed to [`Engine::new`]. Child processes always redirect stdout/stderr to
//! `core.log` so startup failures can be diagnosed from the last few lines.
//! Real-delay tests run completely separate transient processes with unique
//! config files and free ports, leaving a live engine untouched.

use crate::config::{
    PoolOptions, SingleOptions, build_custom_runtime_config, build_singbox_pool_with_groups,
    build_singbox_pool_with_settings, build_singbox_single_with_settings,
    build_singbox_single_with_template, build_singbox_tun_frontend_config, build_xray_config,
    build_xray_config_with_settings, sing_box_supported, xray_required, xray_supported,
};
use crate::measure::{
    SpeedSample, UdpTarget, measure_download_speed, page_size_bytes_from_kb, parse_udp_target,
    socks5_udp_probe,
};
use crate::model::{CoreChoice, PolicyGroup, Profile, Settings};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
#[cfg(test)]
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Types

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreKind {
    SingBox,
    Xray,
}

impl CoreKind {
    pub fn label(self) -> &'static str {
        match self {
            CoreKind::SingBox => "sing-box",
            CoreKind::Xray => "Xray",
        }
    }

    fn binary_names(self) -> &'static [&'static str] {
        match self {
            CoreKind::SingBox if cfg!(windows) => &["sing-box.exe", "sing_box.exe"],
            CoreKind::Xray if cfg!(windows) => &["xray.exe"],
            CoreKind::SingBox => &["sing-box", "sing_box"],
            CoreKind::Xray => &["xray"],
        }
    }

    fn v2rayn_rel(self) -> &'static str {
        match self {
            CoreKind::SingBox if cfg!(windows) => "sing_box/sing-box.exe",
            CoreKind::Xray if cfg!(windows) => "xray/xray.exe",
            CoreKind::SingBox => "sing_box/sing-box",
            CoreKind::Xray => "xray/xray",
        }
    }

    fn env_var(self) -> &'static str {
        match self {
            CoreKind::SingBox => "BIFROST_SING_BOX",
            CoreKind::Xray => "BIFROST_XRAY",
        }
    }
}

impl fmt::Display for CoreKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("core not found: {0}")]
    NotFound(String),
    #[error("port {0} is already in use")]
    PortInUse(u16),
    #[error("failed to start core: {0}")]
    StartFailed(String),
    #[error("core start timed out: {0}")]
    Timeout(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("clash api error: {0}")]
    Http(String),
}

/// Live traffic snapshot from the Clash API `/connections` endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    pub up_bps: u64,
    pub down_bps: u64,
    pub total_up: u64,
    pub total_down: u64,
    pub connections: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    Traffic(Traffic),
    /// Per-chain (outbound tag/remark) traffic deltas from `/connections`.
    ProfileTraffic(Vec<(String, u64, u64)>),
    /// Live active connection records from `/connections` (sing-box pool only).
    Connections(Vec<ConnectionRecord>),
    Exited { message: String },
}

/// Core binaries discovered on this machine. `None` when unavailable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoreAvailability {
    pub sing_box: Option<PathBuf>,
    pub xray: Option<PathBuf>,
}

impl CoreAvailability {
    pub fn missing_for(&self, core: CoreKind, settings: &Settings) -> Option<CoreKind> {
        if core == CoreKind::Xray && self.xray.is_none() {
            return Some(CoreKind::Xray);
        }
        let needs_frontend = settings.tun.route_only_frontend() && settings.tun.integration != "linux_helper";
        if self.sing_box.is_none() && (core == CoreKind::SingBox || needs_frontend) {
            return Some(CoreKind::SingBox);
        }
        None
    }
}

/// Result of starting a sing-box pool (or single) process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolHandleInfo {
    pub pid: u32,
    pub mixed_port: u16,
    /// Clash API port; `None` for single-profile configs without Clash API.
    pub api_port: Option<u16>,
    pub profiles: usize,
}

/// Options for [`real_test`].
pub struct RealTestOptions<'a> {
    /// Worker count; 0 uses `Settings::real_test_concurrency`.
    pub concurrency: usize,
    pub on_result: &'a (dyn Fn(&str, Result<u32, String>) + Send + Sync),
}

impl<'a> RealTestOptions<'a> {
    pub fn new(on_result: &'a (dyn Fn(&str, Result<u32, String>) + Send + Sync)) -> Self {
        Self {
            concurrency: 0,
            on_result,
        }
    }
}

/// One active connection reported by the Clash API `/connections` endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionRecord {
    pub id: String,
    pub chains: Vec<String>,
    pub upload: u64,
    pub download: u64,
    pub host: String,
    pub destination_ip: String,
    pub destination_port: u16,
    pub network: String,
    pub rule: String,
    pub rule_payload: String,
    pub start: String,
    pub process: String,
}

/// One member of a Clash API proxy group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyMember {
    pub name: String,
    pub kind: String,
    pub now: bool,
    pub alive: Option<bool>,
    pub delay_ms: Option<u32>,
}

/// A selectable/url-test/fallback/load-balance proxy group from Clash API `/proxies`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyGroup {
    pub name: String,
    pub kind: String,
    pub now: String,
    pub all: Vec<String>,
    pub members: Vec<ProxyMember>,
}

/// Raw cumulative counters from the Clash API.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionTotals {
    pub upload_total: u64,
    pub download_total: u64,
    pub connections: u32,
    pub records: Vec<ConnectionRecord>,
}

// ---------------------------------------------------------------------------
// Core discovery

fn is_executable_file(path: &Path) -> bool {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return false,
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

struct DiscoveryInputs<'a> {
    explicit: &'a str,
    env_override: Option<&'a std::ffi::OsStr>,
    path_var: Option<&'a std::ffi::OsStr>,
    home: Option<&'a Path>,
    system_dirs: &'a [PathBuf],
}

fn discover_core(kind: CoreKind, input: &DiscoveryInputs<'_>) -> Result<PathBuf, EngineError> {
    let explicit = input.explicit.trim();
    if !explicit.is_empty() {
        let path = PathBuf::from(explicit);
        if is_executable_file(&path) {
            return Ok(path);
        }
        return Err(EngineError::NotFound(format!(
            "{} not found or not executable at {}",
            kind.label(),
            path.display()
        )));
    }
    if let Some(env_path) = input.env_override {
        let p = PathBuf::from(env_path);
        if !env_path.is_empty() && is_executable_file(&p) {
            return Ok(p);
        }
    }
    if let Some(path_var) = input.path_var {
        for dir in std::env::split_paths(path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            for name in kind.binary_names() {
                let candidate = dir.join(name);
                if is_executable_file(&candidate) {
                    return Ok(candidate);
                }
            }
        }
    }
    if let Some(home) = input.home {
        let rel = kind.v2rayn_rel();
        let candidates = [
            home.join(".local/share/v2rayN/bin").join(rel),
            home.join(".config/v2rayN/bin").join(rel),
        ];
        for candidate in candidates {
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
    }
    for dir in input.system_dirs {
        for name in kind.binary_names() {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
    }
    Err(EngineError::NotFound(format!(
        "{} not found — set its path in Settings",
        kind.label()
    )))
}

/// Resolve the core binary for `kind`:
/// explicit settings path -> env (`BIFROST_SING_BOX` / `BIFROST_XRAY`) -> PATH
/// -> v2rayN bin dirs -> `/usr/bin`, `/usr/local/bin`.
pub fn find_core(kind: CoreKind, settings: &Settings) -> Result<PathBuf, EngineError> {
    let explicit = match kind {
        CoreKind::SingBox => settings.sing_box_path.as_str(),
        CoreKind::Xray => settings.xray_path.as_str(),
    };
    let env_override = std::env::var_os(kind.env_var());
    let path_var = std::env::var_os("PATH");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let system_dirs = [PathBuf::from("/usr/bin"), PathBuf::from("/usr/local/bin")];
    discover_core(
        kind,
        &DiscoveryInputs {
            explicit,
            env_override: env_override.as_deref(),
            path_var: path_var.as_deref(),
            home: home.as_deref(),
            system_dirs: &system_dirs,
        },
    )
}

/// Discover both cores without spawning anything.
pub fn core_available(settings: &Settings) -> CoreAvailability {
    CoreAvailability {
        sing_box: find_core(CoreKind::SingBox, settings).ok(),
        xray: find_core(CoreKind::Xray, settings).ok(),
    }
}

// ---------------------------------------------------------------------------
// Small helpers

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn short(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        return t.to_string();
    }
    let cut: String = t.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_test_paths(run_dir: &Path, kind: &str) -> (PathBuf, PathBuf) {
    let n = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = format!("test-{}-{n}", std::process::id());
    (
        run_dir.join(format!("{base}.json")),
        run_dir.join(format!("{kind}-{base}.log")),
    )
}

use crate::store::write_private;

fn port_free(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn tcp_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
}

/// sing-box 1.13 implements address filtering on the route rule itself.
/// Only adapt Bifrost-generated filters. Raw DNS and templates stay untouched.
pub(crate) fn adapt_dns_for_core(config: &mut serde_json::Value, bin: &Path) {
    let Some(rules) = config
        .pointer_mut("/dns/rules")
        .and_then(|v| v.as_array_mut())
    else {
        return;
    };
    let is_evaluation = |v: &serde_json::Value| {
        v["action"] == "evaluate"
            && v["tag"]
                .as_str()
                .is_some_and(|t| t.starts_with("direct-response-"))
    };
    if !rules.iter().any(is_evaluation) {
        return;
    }
    let Ok(version) = crate::updates::core_version(CoreKind::SingBox, bin) else {
        return;
    };
    if !version.starts_with("1.13.") {
        return;
    }
    let mut legacy = Vec::new();
    let mut iter = std::mem::take(rules).into_iter().peekable();
    while let Some(mut rule) = iter.next() {
        if !is_evaluation(&rule) {
            legacy.push(rule);
            continue;
        }
        let tag = rule["tag"].take();
        let fields = rule.as_object_mut().unwrap();
        fields.remove("tag");
        fields.remove("action");
        while let Some(response) =
            iter.next_if(|v| v["match_response"] == tag && v["action"] == "respond")
        {
            let mut route = rule.clone();
            if let Some(cidrs) = response.get("ip_cidr") {
                route["ip_cidr"] = cidrs.clone();
            }
            if let Some(sets) = response["rule_set"].as_array() {
                let mut tags = route["rule_set"].as_array().cloned().unwrap_or_default();
                tags.extend_from_slice(sets);
                route["rule_set"] = json!(tags);
            }
            legacy.push(route);
        }
    }
    *rules = legacy;
}

// A process-local key keeps the control API private even on multi-user hosts.
// Per-port tokens prevent a transient probe from receiving the main controller's token.
fn controller_token(port: u16) -> String {
    use ring::{hmac, rand::SystemRandom};
    static KEY: std::sync::OnceLock<hmac::Key> = std::sync::OnceLock::new();
    let key = KEY.get_or_init(|| {
        hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())
            .expect("OS randomness unavailable")
    });
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(hmac::sign(key, &port.to_be_bytes()).as_ref())
}

fn secure_controller(config: &mut serde_json::Value, port: u16) -> Result<(), EngineError> {
    let api = config
        .pointer_mut("/experimental/clash_api")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| {
            EngineError::StartFailed("Pool configuration requires the Clash API".into())
        })?;
    api.insert(
        "external_controller".into(),
        json!(format!("127.0.0.1:{port}")),
    );
    api.insert("secret".into(), json!(controller_token(port)));
    Ok(())
}

fn http_client(port: u16, timeout: Duration) -> Result<reqwest::blocking::Client, EngineError> {
    use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
    let mut headers = HeaderMap::new();
    let mut auth = HeaderValue::from_str(&format!("Bearer {}", controller_token(port))).unwrap();
    auth.set_sensitive(true);
    headers.insert(AUTHORIZATION, auth);
    reqwest::blocking::Client::builder()
        .no_proxy()
        .default_headers(headers)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| EngineError::Http(e.to_string()))
}

fn api_ready(api_port: u16) -> bool {
    let Ok(client) = http_client(api_port, Duration::from_millis(200)) else {
        return false;
    };
    let url = format!("http://127.0.0.1:{api_port}/version");
    match client.get(&url).send() {
        Ok(resp) if resp.status().is_success() => true,
        _ => {
            let url = format!("http://127.0.0.1:{api_port}/proxies");
            client
                .get(&url)
                .send()
                .map(|r| r.status().is_success())
                .unwrap_or(false)
        }
    }
}

fn tail_of_file(path: &Path, lines: usize) -> String {
    let tail = read_log_tail(path, lines, 64 * 1024).unwrap_or_default();
    if tail.is_empty() {
        "(no core log output)".to_string()
    } else {
        short(&tail, 800)
    }
}

/// Read at most `max_lines` and `max_bytes` from the end of a core log file safely.
/// Returns an empty string when the file does not exist; invalid UTF-8 is replaced.
pub fn read_log_tail(
    path: &Path,
    max_lines: usize,
    max_bytes: usize,
) -> Result<String, String> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(format!("could not open core log: {e}")),
    };
    if meta.is_dir() {
        return Err("core log path is a directory".to_string());
    }
    let limit = max_bytes.max(1024) as u64;
    let mut f = File::open(path).map_err(|e| format!("could not open core log: {e}"))?;
    let mut start = 0u64;
    if meta.len() > limit {
        use std::io::Seek;
        start = meta.len() - limit;
        f.seek(io::SeekFrom::Start(start))
            .map_err(|e| format!("could not read core log: {e}"))?;
    }
    let mut buf = Vec::new();
    f.take(limit).read_to_end(&mut buf)
        .map_err(|e| format!("could not read core log: {e}"))?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0
        && let Some(pos) = text.find('\n')
    {
        text = text[pos + 1..].to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let max_lines = max_lines.max(1);
    let tail_start = lines.len().saturating_sub(max_lines);
    Ok(lines[tail_start..].join("\n"))
}

/// Truncate a core log file (used by the Clear logs action). Missing files are ignored.
pub fn clear_log_file(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let parent = path.parent();
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|e| format!("could not open log folder: {e}"))?;
    }
    let f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|e| format!("could not clear core log: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    drop(f);
    Ok(())
}

/// Filter log lines by a regular expression (case-insensitive). Invalid patterns fall back to a
/// literal case-insensitive substring match and return the regex error for an inline warning.
pub fn filter_log_lines(lines: &[String], pattern: &str) -> (Vec<String>, Option<String>) {
    let pat = pattern.trim();
    if pat.is_empty() {
        return (lines.to_vec(), None);
    }
    match regex::RegexBuilder::new(pat).case_insensitive(true).build() {
        Ok(re) => (
            lines.iter().filter(|l| re.is_match(l)).cloned().collect(),
            None,
        ),
        Err(e) => {
            let needle = pat.to_lowercase();
            (
                lines
                    .iter()
                    .filter(|l| l.to_lowercase().contains(&needle))
                    .cloned()
                    .collect(),
                Some(format!("Invalid regex — matching literally ({e})")),
            )
        }
    }
}

/// Parse a Clash API `/connections` JSON body into totals and per-connection
/// records (chains, upload/download counters).
pub fn parse_connections_body(body: &str) -> Result<ConnectionTotals, EngineError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    let upload_total = value
        .get("uploadTotal")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let download_total = value
        .get("downloadTotal")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let mut records = Vec::new();
    if let Some(items) = value.get("connections").and_then(|v| v.as_array()) {
        for (idx, item) in items.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("conn-{idx}"));
            let chains = item
                .get("chains")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let upload = item.get("upload").and_then(|v| v.as_u64()).unwrap_or(0);
            let download = item.get("download").and_then(|v| v.as_u64()).unwrap_or(0);
            let metadata = item.get("metadata");
            let meta_str = |key: &str| -> String {
                metadata
                    .and_then(|m| m.get(key))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string()
            };
            let host = meta_str("host");
            let destination_ip = meta_str("destinationIP");
            let mut destination_port = metadata
                .and_then(|m| m.get("destinationPort"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if destination_port == 0 {
                destination_port = metadata
                    .and_then(|m| m.get("destinationPort"))
                    .and_then(|v| v.as_str())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
            }
            let destination_port = u16::try_from(destination_port).unwrap_or(0);
            let network = meta_str("network");
            let process = {
                let p = meta_str("process");
                if p.is_empty() { meta_str("processPath") } else { p }
            };
            let rule = item
                .get("rule")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let rule_payload = item
                .get("rulePayload")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let start = item
                .get("start")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            records.push(ConnectionRecord {
                id,
                chains,
                upload,
                download,
                host,
                destination_ip,
                destination_port,
                network,
                rule,
                rule_payload,
                start,
                process,
            });
        }
    }
    let connections = records.len() as u32;
    Ok(ConnectionTotals {
        upload_total,
        download_total,
        connections,
        records,
    })
}

/// Clash API `GET /connections`, parsed into cumulative totals and connection
/// records.
pub fn read_connections(api_port: u16) -> Result<ConnectionTotals, EngineError> {
    let client = http_client(api_port, Duration::from_millis(800))?;
    let url = format!("http://127.0.0.1:{api_port}/connections");
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    if !resp.status().is_success() {
        return Err(EngineError::Http(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let body = resp
        .text()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    parse_connections_body(&body)
}

/// Parse a Clash API `/proxies` JSON body into proxy groups (entries with an `all` list).
pub fn parse_proxies_body(body: &str) -> Result<Vec<ProxyGroup>, EngineError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    let map = value
        .get("proxies")
        .and_then(|v| v.as_object())
        .ok_or_else(|| EngineError::Http("proxies object missing".to_string()))?;
    let mut groups = Vec::new();
    for (name, entry) in map {
        let Some(all) = entry.get("all").and_then(|v| v.as_array()) else {
            continue;
        };
        let names: Vec<String> = all
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if names.is_empty() {
            continue;
        }
        let kind = entry
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("Selector")
            .to_string();
        let now = entry
            .get("now")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut members = Vec::new();
        for member_name in &names {
            let member = map.get(member_name);
            let delay_ms = member
                .and_then(|m| m.get("history"))
                .and_then(|h| h.as_array())
                .and_then(|h| h.last())
                .and_then(|last| last.get("delay"))
                .and_then(|d| d.as_u64())
                .and_then(|d| u32::try_from(d).ok());
            members.push(ProxyMember {
                name: member_name.clone(),
                kind: member
                    .and_then(|m| m.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                now: member_name == &now,
                alive: member.and_then(|m| m.get("alive")).and_then(|v| v.as_bool()),
                delay_ms,
            });
        }
        groups.push(ProxyGroup {
            name: name.clone(),
            kind,
            now,
            all: names,
            members,
        });
    }
    groups.sort_by(|a, b| {
        let rank = |k: &str| match k {
            "Selector" => 0,
            "URLTest" => 1,
            "Fallback" => 2,
            _ => 3,
        };
        rank(&a.kind)
            .cmp(&rank(&b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(groups)
}

/// Clash API `GET /proxies`, parsed into proxy groups.
pub fn read_proxies(api_port: u16) -> Result<Vec<ProxyGroup>, EngineError> {
    let client = http_client(api_port, Duration::from_millis(800))?;
    let url = format!("http://127.0.0.1:{api_port}/proxies");
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    if !resp.status().is_success() {
        return Err(EngineError::Http(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let body = resp
        .text()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    parse_proxies_body(&body)
}

/// Close one active connection via Clash API `DELETE /connections/:id`.
pub fn close_connection(api_port: u16, id: &str) -> Result<(), EngineError> {
    let id = id.trim();
    if id.is_empty() {
        return Err(EngineError::Http("connection id is empty".to_string()));
    }
    let enc_id = utf8_percent_encode(id, NON_ALPHANUMERIC).to_string();
    let client = http_client(api_port, Duration::from_secs(3))?;
    let url = format!("http://127.0.0.1:{api_port}/connections/{enc_id}");
    let resp = client
        .delete(&url)
        .send()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    let status = resp.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(EngineError::Http(format!(
            "close connection failed: HTTP {}",
            status.as_u16()
        )))
    }
}

/// Close every active connection via Clash API `DELETE /connections`.
pub fn close_all_connections(api_port: u16) -> Result<(), EngineError> {
    let client = http_client(api_port, Duration::from_secs(3))?;
    let url = format!("http://127.0.0.1:{api_port}/connections");
    let resp = client
        .delete(&url)
        .send()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    let status = resp.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(EngineError::Http(format!(
            "close all connections failed: HTTP {}",
            status.as_u16()
        )))
    }
}

/// Compute per-chain byte deltas since the previous poll.
///
/// `prev` maps connection id -> last seen `(upload, download)`; it is updated
/// in place and closed connections are dropped. Each connection's delta is
/// attributed to every chain entry except reserved selector/direct tags so the
/// backend can match tags/remarks to profiles. Returns `(chain, up, down)`.
pub fn diff_chain_traffic(
    prev: &mut HashMap<String, (u64, u64)>,
    records: &[ConnectionRecord],
) -> Vec<(String, u64, u64)> {
    let mut current = HashMap::new();
    let mut per_chain: Vec<(String, u64, u64)> = Vec::new();
    for rec in records {
        current.insert(rec.id.clone(), (rec.upload, rec.download));
        let (pu, pd) = prev.get(&rec.id).copied().unwrap_or((0, 0));
        let du = rec.upload.saturating_sub(pu);
        let dd = rec.download.saturating_sub(pd);
        if du == 0 && dd == 0 {
            continue;
        }
        for chain in &rec.chains {
            let tag = chain.trim();
            if tag.is_empty()
                || tag.eq_ignore_ascii_case("proxy")
                || tag.eq_ignore_ascii_case("direct")
                || tag.eq_ignore_ascii_case("reject")
                || tag.eq_ignore_ascii_case("block")
            {
                continue;
            }
            if let Some(entry) = per_chain.iter_mut().find(|e| e.0 == tag) {
                entry.1 = entry.1.saturating_add(du);
                entry.2 = entry.2.saturating_add(dd);
            } else {
                per_chain.push((tag.to_string(), du, dd));
            }
        }
    }
    *prev = current;
    per_chain
}

/// Switch a member of the named proxy group/selector in the Clash API
/// (`PUT /proxies/<group>`); defaults to the pool `proxy` selector.
pub fn switch_proxy(api_port: u16, group: &str, member: &str) -> Result<(), EngineError> {
    let group = group.trim();
    let group = if group.is_empty() { "proxy" } else { group };
    let enc_group = utf8_percent_encode(group, NON_ALPHANUMERIC).to_string();
    let client = http_client(api_port, Duration::from_secs(3))?;
    let url = format!("http://127.0.0.1:{api_port}/proxies/{enc_group}");
    let body = serde_json::to_string(&json!({ "name": member }))
        .map_err(|e| EngineError::Http(e.to_string()))?;
    let resp = client
        .put(&url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .map_err(|e| EngineError::Http(short(&e.to_string(), 160)))?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    let body = resp.text().unwrap_or_default();
    Err(EngineError::Http(format!(
        "switch failed ({}): {}",
        status.as_u16(),
        short(&body, 160)
    )))
}

/// Switch the `proxy` selector in the sing-box Clash API.
pub fn clash_switch(api_port: u16, tag: &str) -> Result<(), EngineError> {
    switch_proxy(api_port, "proxy", tag)
}

/// Clash API delay test for a single outbound tag.
///
/// Maps HTTP 408/504 to `"timeout"` and every other failure to a short
/// message such as `"failed"`.
pub fn api_delay(api_port: u16, tag: &str, url: &str, timeout_ms: u32) -> Result<u32, String> {
    let enc_tag = utf8_percent_encode(tag, NON_ALPHANUMERIC).to_string();
    let enc_url = utf8_percent_encode(url, NON_ALPHANUMERIC).to_string();
    let req_url = format!(
        "http://127.0.0.1:{api_port}/proxies/{enc_tag}/delay?timeout={timeout_ms}&url={enc_url}"
    );
    let timeout = Duration::from_millis(timeout_ms as u64 + 1500).max(Duration::from_millis(2000));
    let client = http_client(api_port, timeout).map_err(|e| e.to_string())?;
    let resp = match client.get(&req_url).send() {
        Ok(r) => r,
        Err(e) => {
            if e.is_timeout() {
                return Err("timeout".to_string());
            }
            return Err("failed".to_string());
        }
    };
    let status = resp.status();
    if status.as_u16() == 408 || status.as_u16() == 504 {
        return Err("timeout".to_string());
    }
    if !status.is_success() {
        return Err("failed".to_string());
    }
    let body = resp.text().map_err(|_| "failed".to_string())?;
    let value: serde_json::Value = serde_json::from_str(&body).map_err(|_| "failed".to_string())?;
    let delay = value
        .get("delay")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "failed".to_string())?;
    Ok(u32::try_from(delay).unwrap_or(u32::MAX).max(1))
}

// ---------------------------------------------------------------------------
// Engine

/// Owns at most one live core process. `stop()` is idempotent; `Drop` kills
/// the child so no orphan processes remain.
pub struct Engine {
    run_dir: PathBuf,
    log_file: PathBuf,
    child: Arc<Mutex<Option<Child>>>,
    /// Auxiliary companion processes (for example the sing-box TUN front-end
    /// used by the Xray route-only integration). Killed by `stop()`.
    extra_children: Vec<Child>,
    #[cfg(target_os="linux")]
    helper: Option<crate::tun_helper::Lease>,
    /// TUN interface whose system DNS was redirected to the gateway.
    tun_dns_interface: Option<String>,
    monitor_stop: Option<Arc<AtomicBool>>,
    monitor: Option<JoinHandle<()>>,
    kind: Option<CoreKind>,
    pool: bool,
    mixed_port: Option<u16>,
    api_port: Option<u16>,
    log_to_file: bool,
}

impl Engine {
    pub fn new(run_dir: impl Into<PathBuf>, log_file: impl Into<PathBuf>) -> Self {
        Self {
            run_dir: run_dir.into(),
            log_file: log_file.into(),
            child: Arc::new(Mutex::new(None)),
            extra_children: Vec::new(),
            #[cfg(target_os="linux")]
            helper: None,
            tun_dns_interface: None,
            monitor_stop: None,
            monitor: None,
            kind: None,
            pool: false,
            mixed_port: None,
            api_port: None,
            log_to_file: true,
        }
    }

    /// Whether child stdout/stderr is written to `logs/core.log` (off redirects to null).
    pub fn set_log_to_file(&mut self, on: bool) {
        self.log_to_file = on;
    }

    pub fn log_to_file(&self) -> bool {
        self.log_to_file
    }

    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    pub fn log_file(&self) -> &Path {
        &self.log_file
    }

    pub fn current_kind(&self) -> Option<CoreKind> {
        self.kind
    }

    pub fn is_pool(&self) -> bool {
        self.pool
    }

    pub fn mixed_port(&self) -> Option<u16> {
        self.mixed_port
    }

    pub fn api_port(&self) -> Option<u16> {
        self.api_port
    }

    /// Whether the current child process is alive (reaps it if it exited).
    pub fn is_running(&self) -> bool {
        let mut guard = lock(&self.child);
        let Some(ch) = guard.as_mut() else {
            return false;
        };
        match ch.try_wait() {
            Ok(None) => true,
            _ => {
                guard.take();
                false
            }
        }
    }

    fn truncate_log(&self) -> io::Result<File> {
        if let Some(parent) = self.log_file.parent() {
            fs::create_dir_all(parent)?;
        }
        let f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.log_file)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.log_file, fs::Permissions::from_mode(0o600));
        }
        Ok(f)
    }

    fn spawn_core(
        &self,
        bin: &Path,
        args: &[&std::ffi::OsStr],
        label: &str,
    ) -> Result<Child, EngineError> {
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(&self.run_dir)
            .stdin(Stdio::null());
        if self.log_to_file {
            let log = self.truncate_log()?;
            let log_err = log.try_clone()?;
            cmd.stdout(Stdio::from(log))
                .stderr(Stdio::from(log_err));
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        if label == "xray" {
            let geodir = self
                .run_dir
                .parent()
                .map(|p| p.join("geo"))
                .unwrap_or_else(|| self.run_dir.join("geo"));
            if geodir.is_dir() {
                cmd.env("XRAY_LOCATION_ASSET", &geodir);
            }
        }
        cmd.spawn()
            .map_err(|e| EngineError::StartFailed(format!("failed to start {label}: {e}")))
    }

    fn spawn_aux_core(
        &self,
        bin: &Path,
        args: &[&std::ffi::OsStr],
        label: &str,
    ) -> Result<Child, EngineError> {
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(&self.run_dir)
            .stdin(Stdio::null());
        if self.log_to_file {
            if let Some(parent) = self.log_file.parent() {
                fs::create_dir_all(parent)?;
            }
            let log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.log_file)?;
            let log_err = log.try_clone()?;
            cmd.stdout(Stdio::from(log)).stderr(Stdio::from(log_err));
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        cmd.spawn()
            .map_err(|e| EngineError::StartFailed(format!("failed to start {label}: {e}")))
    }

    #[cfg(target_os="linux")]
    pub fn start_helper(&mut self, settings:&Settings, notify:Box<dyn Fn(EngineEvent)+Send+Sync>)->Result<(),String>{
        if self.helper.is_none() {
            self.helper=Some(crate::tun_helper::start(settings,self.child.clone(),notify)?);
        }
        Ok(())
    }

    /// Apply the optional "auto system DNS to gateway" platform hook.
    fn configure_tun_platform(&mut self, settings: &Settings) {
        if !settings.tun.enabled {
            return;
        }
        if !settings.tun.auto_system_dns
            || crate::tun::canonical_dns_mode(&settings.tun.dns_mode) != "gateway"
        {
            return;
        }
        let Some(gateway) = crate::tun::gateway_address(&settings.tun) else {
            return;
        };
        let iface = settings.tun.interface_name.trim().to_string();
        if crate::tun_platform::apply_system_dns(&iface, &gateway, true).is_ok() {
            self.tun_dns_interface = Some(iface);
        }
    }

    /// Start the companion sing-box TUN front-end for the `xray_route_only`
    /// integration, forwarding all TUN traffic to `mixed_port` over SOCKS5.
    pub fn start_tun_frontend(
        &mut self,
        settings: &Settings,
        mixed_port: u16,
        sing_box_bin: &Path,
        timeout: Duration,
    ) -> Result<(), EngineError> {
        // Reuse an already-live front-end (for example when switching nodes in
        // an existing sing-box pool without restarting the engine).
        if self
            .extra_children
            .iter_mut()
            .any(|ch| matches!(ch.try_wait(), Ok(None)))
        {
            return Ok(());
        }
        let mut config = build_singbox_tun_frontend_config(settings, mixed_port)
            .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
        adapt_dns_for_core(&mut config, sing_box_bin);
        let config_path = self.run_dir.join("tun-frontend.json");
        let bytes = serde_json::to_vec_pretty(&config).map_err(io::Error::other)?;
        write_private(&config_path, &bytes)?;
        let args = [
            std::ffi::OsStr::new("run"),
            std::ffi::OsStr::new("-c"),
            config_path.as_os_str(),
        ];
        let child = self.spawn_aux_core(sing_box_bin, &args, "sing-box TUN front-end")?;
        self.extra_children.push(child);
        // TUN creation has no TCP readiness probe; watch briefly so permission
        // errors and config rejections surface as connection failures.
        let wait = timeout.min(Duration::from_millis(800));
        let deadline = Instant::now() + wait;
        loop {
            if let Some(ch) = self.extra_children.last_mut() {
                match ch.try_wait() {
                    Ok(Some(status)) => {
                        let _ = self.extra_children.pop();
                        let tail = tail_of_file(&self.log_file, 8);
                        return Err(EngineError::StartFailed(format!(
                            "sing-box TUN front-end exited early ({status}): {tail}"
                        )));
                    }
                    Ok(None) => {}
                    Err(_) => {}
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        self.configure_tun_platform(settings);
        Ok(())
    }

    /// Start the sing-box pool with a selector + Clash API and attach a
    /// monitor thread that emits traffic/exited events every second.
    pub fn start_pool(
        &mut self,
        profiles: &[Profile],
        opts: &PoolOptions<'_>,
        sing_box_bin: &Path,
        timeout: Duration,
        on_event: Box<dyn Fn(EngineEvent) + Send + Sync>,
    ) -> Result<PoolHandleInfo, EngineError> {
        self.start_pool_with_groups(profiles, &[], opts, None, sing_box_bin, timeout, on_event)
    }

    /// Pool starter with policy groups and an optional config template.
    #[allow(clippy::too_many_arguments)]
    pub fn start_pool_with_groups(
        &mut self,
        profiles: &[Profile],
        groups: &[PolicyGroup],
        opts: &PoolOptions<'_>,
        template: Option<&str>,
        sing_box_bin: &Path,
        timeout: Duration,
        on_event: Box<dyn Fn(EngineEvent) + Send + Sync>,
    ) -> Result<PoolHandleInfo, EngineError> {
        self.start_pool_with_groups_inner(
            profiles, groups, opts, template, None, sing_box_bin, timeout, on_event,
        )
    }

    /// Pool starter applying connection/tuning settings.
    #[allow(clippy::too_many_arguments)]
    pub fn start_pool_with_groups_settings(
        &mut self,
        profiles: &[Profile],
        groups: &[PolicyGroup],
        opts: &PoolOptions<'_>,
        template: Option<&str>,
        settings: &Settings,
        sing_box_bin: &Path,
        timeout: Duration,
        on_event: Box<dyn Fn(EngineEvent) + Send + Sync>,
    ) -> Result<PoolHandleInfo, EngineError> {
        self.start_pool_with_groups_inner(
            profiles,
            groups,
            opts,
            template,
            Some(settings),
            sing_box_bin,
            timeout,
            on_event,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_pool_with_groups_inner(
        &mut self,
        profiles: &[Profile],
        groups: &[PolicyGroup],
        opts: &PoolOptions<'_>,
        template: Option<&str>,
        settings: Option<&Settings>,
        sing_box_bin: &Path,
        timeout: Duration,
        on_event: Box<dyn Fn(EngineEvent) + Send + Sync>,
    ) -> Result<PoolHandleInfo, EngineError> {
        if let Some(settings) = settings {
            self.log_to_file = settings.log.to_file;
        }
        self.stop();
        if opts.mixed_port == opts.api_port {
            return Err(EngineError::StartFailed(
                "mixed port and API port must differ".to_string(),
            ));
        }
        if !port_free(opts.mixed_port) {
            return Err(EngineError::PortInUse(opts.mixed_port));
        }
        if !port_free(opts.api_port) {
            return Err(EngineError::PortInUse(opts.api_port));
        }
        let mut config = match settings {
            Some(settings) => {
                build_singbox_pool_with_settings(profiles, groups, opts, template, settings)
            }
            None => build_singbox_pool_with_groups(profiles, groups, opts, template),
        }
        .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
        secure_controller(&mut config, opts.api_port)?;
        adapt_dns_for_core(&mut config, sing_box_bin);
        let config_path = self.run_dir.join("sing-box.json");
        let bytes = serde_json::to_vec_pretty(&config).map_err(io::Error::other)?;
        write_private(&config_path, &bytes)?;

        let args = [
            std::ffi::OsStr::new("run"),
            std::ffi::OsStr::new("-c"),
            config_path.as_os_str(),
        ];
        let child = self.spawn_core(sing_box_bin, &args, "sing-box")?;
        let pid = child.id();
        *lock(&self.child) = Some(child);

        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut guard = lock(&self.child);
                if let Some(ch) = guard.as_mut()
                    && let Ok(Some(status)) = ch.try_wait()
                {
                    drop(guard);
                    let tail = tail_of_file(&self.log_file, 8);
                    self.stop();
                    return Err(EngineError::StartFailed(format!(
                        "sing-box exited early ({status}): {tail}"
                    )));
                }
            }
            if tcp_open(opts.mixed_port) && api_ready(opts.api_port) {
                break;
            }
            if Instant::now() >= deadline {
                let tail = tail_of_file(&self.log_file, 8);
                self.stop();
                return Err(EngineError::StartFailed(format!(
                    "timed out waiting for sing-box: {tail}"
                )));
            }
            thread::sleep(Duration::from_millis(50));
        }

        self.kind = Some(CoreKind::SingBox);
        self.pool = true;
        self.mixed_port = Some(opts.mixed_port);
        self.api_port = Some(opts.api_port);

        let stop_flag = Arc::new(AtomicBool::new(false));
        self.monitor_stop = Some(stop_flag.clone());
        let child_arc = self.child.clone();
        let api_port = opts.api_port;
        let callback: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::from(on_event);
        let handle = thread::Builder::new()
            .name("bifrost-engine-monitor".into())
            .spawn(move || monitor_loop(child_arc, stop_flag, api_port, callback))
            .map_err(|e| {
                self.stop();
                EngineError::StartFailed(format!("failed to spawn monitor: {e}"))
            })?;
        self.monitor = Some(handle);
        if let Some(settings) = settings
            && settings.tun.native_singbox()
        {
            self.configure_tun_platform(settings);
        }

        Ok(PoolHandleInfo {
            pid,
            mixed_port: opts.mixed_port,
            api_port: Some(opts.api_port),
            profiles: profiles.len(),
        })
    }

    /// Start a single-profile sing-box config (no Clash API/traffic monitor).
    /// Used as a fallback when the pool cannot start.
    pub fn start_singbox_single(
        &mut self,
        profile: &Profile,
        opts: &SingleOptions,
        sing_box_bin: &Path,
        timeout: Duration,
    ) -> Result<PoolHandleInfo, EngineError> {
        self.start_singbox_single_with_template(profile, opts, None, sing_box_bin, timeout)
    }

    /// Single-profile sing-box starter with an optional config template.
    pub fn start_singbox_single_with_template(
        &mut self,
        profile: &Profile,
        opts: &SingleOptions,
        template: Option<&str>,
        sing_box_bin: &Path,
        timeout: Duration,
    ) -> Result<PoolHandleInfo, EngineError> {
        self.start_singbox_single_inner(profile, opts, template, None, sing_box_bin, timeout)
    }

    /// Single-profile sing-box starter applying connection/tuning settings.
    pub fn start_singbox_single_with_settings(
        &mut self,
        profile: &Profile,
        opts: &SingleOptions,
        template: Option<&str>,
        settings: &Settings,
        sing_box_bin: &Path,
        timeout: Duration,
    ) -> Result<PoolHandleInfo, EngineError> {
        self.start_singbox_single_inner(
            profile,
            opts,
            template,
            Some(settings),
            sing_box_bin,
            timeout,
        )
    }

    fn start_singbox_single_inner(
        &mut self,
        profile: &Profile,
        opts: &SingleOptions,
        template: Option<&str>,
        settings: Option<&Settings>,
        sing_box_bin: &Path,
        timeout: Duration,
    ) -> Result<PoolHandleInfo, EngineError> {
        if let Some(settings) = settings {
            self.log_to_file = settings.log.to_file;
        }
        self.stop();
        if !port_free(opts.mixed_port) {
            return Err(EngineError::PortInUse(opts.mixed_port));
        }
        let mut config = match settings {
            Some(settings) => {
                build_singbox_single_with_settings(profile, opts, template, settings)
            }
            None => build_singbox_single_with_template(profile, opts, template),
        }
        .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
        adapt_dns_for_core(&mut config, sing_box_bin);
        let config_path = self.run_dir.join("sing-box-single.json");
        let bytes = serde_json::to_vec_pretty(&config).map_err(io::Error::other)?;
        write_private(&config_path, &bytes)?;

        let args = [
            std::ffi::OsStr::new("run"),
            std::ffi::OsStr::new("-c"),
            config_path.as_os_str(),
        ];
        let child = self.spawn_core(sing_box_bin, &args, "sing-box")?;
        let pid = child.id();
        *lock(&self.child) = Some(child);

        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut guard = lock(&self.child);
                if let Some(ch) = guard.as_mut()
                    && let Ok(Some(status)) = ch.try_wait()
                {
                    drop(guard);
                    let tail = tail_of_file(&self.log_file, 8);
                    self.stop();
                    return Err(EngineError::StartFailed(format!(
                        "sing-box exited early ({status}): {tail}"
                    )));
                }
            }
            if tcp_open(opts.mixed_port) {
                break;
            }
            if Instant::now() >= deadline {
                let tail = tail_of_file(&self.log_file, 8);
                self.stop();
                return Err(EngineError::StartFailed(format!(
                    "timed out waiting for sing-box: {tail}"
                )));
            }
            thread::sleep(Duration::from_millis(50));
        }

        self.kind = Some(CoreKind::SingBox);
        self.pool = false;
        self.mixed_port = Some(opts.mixed_port);
        self.api_port = None;
        if let Some(settings) = settings
            && settings.tun.native_singbox()
        {
            self.configure_tun_platform(settings);
        }
        Ok(PoolHandleInfo {
            pid,
            mixed_port: opts.mixed_port,
            api_port: None,
            profiles: 1,
        })
    }

    /// Start Xray with a single-profile config; waits for the mixed inbound.
    pub fn start_xray_single(
        &mut self,
        profile: &Profile,
        opts: &SingleOptions,
        xray_bin: &Path,
        timeout: Duration,
    ) -> Result<(), EngineError> {
        self.start_xray_config(
            profile,
            std::slice::from_ref(profile),
            &[],
            opts,
            None,
            xray_bin,
            timeout,
        )
    }

    /// Start Xray with chain/policy-group/template support.
    #[allow(clippy::too_many_arguments)]
    pub fn start_xray_config(
        &mut self,
        profile: &Profile,
        all_profiles: &[Profile],
        groups: &[PolicyGroup],
        opts: &SingleOptions,
        template: Option<&str>,
        xray_bin: &Path,
        timeout: Duration,
    ) -> Result<(), EngineError> {
        self.start_xray_config_inner(
            profile,
            all_profiles,
            groups,
            opts,
            template,
            None,
            xray_bin,
            timeout,
        )
    }

    /// Start Xray applying connection/tuning settings.
    #[allow(clippy::too_many_arguments)]
    pub fn start_xray_config_with_settings(
        &mut self,
        profile: &Profile,
        all_profiles: &[Profile],
        groups: &[PolicyGroup],
        opts: &SingleOptions,
        template: Option<&str>,
        settings: &Settings,
        xray_bin: &Path,
        timeout: Duration,
    ) -> Result<(), EngineError> {
        self.start_xray_config_inner(
            profile,
            all_profiles,
            groups,
            opts,
            template,
            Some(settings),
            xray_bin,
            timeout,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_xray_config_inner(
        &mut self,
        profile: &Profile,
        all_profiles: &[Profile],
        groups: &[PolicyGroup],
        opts: &SingleOptions,
        template: Option<&str>,
        settings: Option<&Settings>,
        xray_bin: &Path,
        timeout: Duration,
    ) -> Result<(), EngineError> {
        if let Some(settings) = settings {
            self.log_to_file = settings.log.to_file;
        }
        self.stop();
        if !port_free(opts.mixed_port) {
            return Err(EngineError::PortInUse(opts.mixed_port));
        }
        let config = match settings {
            Some(settings) => build_xray_config_with_settings(
                profile,
                all_profiles,
                groups,
                opts,
                template,
                settings,
            ),
            None => build_xray_config(profile, all_profiles, groups, opts, template),
        }
        .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
        let config_path = self.run_dir.join("xray.json");
        let bytes = serde_json::to_vec_pretty(&config).map_err(io::Error::other)?;
        write_private(&config_path, &bytes)?;

        let args = [
            std::ffi::OsStr::new("run"),
            std::ffi::OsStr::new("-c"),
            config_path.as_os_str(),
        ];
        let child = self.spawn_core(xray_bin, &args, "xray")?;
        *lock(&self.child) = Some(child);

        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut guard = lock(&self.child);
                if let Some(ch) = guard.as_mut()
                    && let Ok(Some(status)) = ch.try_wait()
                {
                    drop(guard);
                    let tail = tail_of_file(&self.log_file, 8);
                    self.stop();
                    return Err(EngineError::StartFailed(format!(
                        "xray exited early ({status}): {tail}"
                    )));
                }
            }
            if tcp_open(opts.mixed_port) {
                break;
            }
            if Instant::now() >= deadline {
                let tail = tail_of_file(&self.log_file, 8);
                self.stop();
                return Err(EngineError::StartFailed(format!(
                    "timed out waiting for xray: {tail}"
                )));
            }
            thread::sleep(Duration::from_millis(50));
        }

        self.kind = Some(CoreKind::Xray);
        self.pool = false;
        self.mixed_port = Some(opts.mixed_port);
        self.api_port = None;
        Ok(())
    }

    /// Start a raw/full custom config profile on `core` (sing-box or Xray).
    /// The config is normalized to listen on `opts.mixed_port`.
    pub fn start_custom(
        &mut self,
        profile: &Profile,
        core: CoreKind,
        opts: &SingleOptions,
        template: Option<&str>,
        bin: &Path,
        timeout: Duration,
    ) -> Result<(), EngineError> {
        self.stop();
        if !port_free(opts.mixed_port) {
            return Err(EngineError::PortInUse(opts.mixed_port));
        }
        let choice = match core {
            CoreKind::SingBox => CoreChoice::SingBox,
            CoreKind::Xray => CoreChoice::Xray,
        };
        let config = build_custom_runtime_config(profile, choice, opts.mixed_port, template)
            .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
        let config_path = self.run_dir.join("custom.json");
        let bytes = serde_json::to_vec_pretty(&config).map_err(io::Error::other)?;
        write_private(&config_path, &bytes)?;
        let args = [
            std::ffi::OsStr::new("run"),
            std::ffi::OsStr::new("-c"),
            config_path.as_os_str(),
        ];
        let child = self.spawn_core(bin, &args, core.label())?;
        *lock(&self.child) = Some(child);

        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut guard = lock(&self.child);
                if let Some(ch) = guard.as_mut()
                    && let Ok(Some(status)) = ch.try_wait()
                {
                    drop(guard);
                    let tail = tail_of_file(&self.log_file, 8);
                    self.stop();
                    return Err(EngineError::StartFailed(format!(
                        "{} exited early ({status}): {tail}",
                        core.label()
                    )));
                }
            }
            if tcp_open(opts.mixed_port) {
                break;
            }
            if Instant::now() >= deadline {
                let tail = tail_of_file(&self.log_file, 8);
                self.stop();
                return Err(EngineError::StartFailed(format!(
                    "timed out waiting for {}: {tail}",
                    core.label()
                )));
            }
            thread::sleep(Duration::from_millis(50));
        }

        self.kind = Some(core);
        self.pool = false;
        self.mixed_port = Some(opts.mixed_port);
        self.api_port = None;
        Ok(())
    }

    /// Switch the live sing-box selector (`PUT /proxies/proxy`).
    pub fn pool_switch(&self, api_port: u16, tag: &str) -> Result<(), EngineError> {
        clash_switch(api_port, tag)
    }

    /// Kill the child (if any), join the monitor and clear status. Idempotent.
    pub fn stop(&mut self) {
        #[cfg(target_os="linux")]
        drop(self.helper.take());
        if let Some(flag) = self.monitor_stop.take() {
            flag.store(true, Ordering::SeqCst);
        }
        let child = lock(&self.child).take();
        if let Some(mut ch) = child {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        for mut ch in self.extra_children.drain(..) {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        if let Some(iface) = self.tun_dns_interface.take() {
            let _ = crate::tun_platform::apply_system_dns(&iface, "", false);
        }
        if let Some(handle) = self.monitor.take() {
            let _ = handle.join();
        }
        self.kind = None;
        self.pool = false;
        self.mixed_port = None;
        self.api_port = None;
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn monitor_loop(
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<AtomicBool>,
    api_port: u16,
    on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
) {
    if stop.load(Ordering::SeqCst) {
        return;
    }
    let mut prev: Option<(Instant, u64, u64)> = None;
    let mut prev_conn: HashMap<String, (u64, u64)> = HashMap::new();
    loop {
        // Interruptible 1 s wait so stop() returns promptly.
        let mut remaining = Duration::from_millis(1000);
        while !remaining.is_zero() {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let slice = remaining.min(Duration::from_millis(50));
            thread::sleep(slice);
            remaining = remaining.saturating_sub(slice);
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        // Detect child exit before polling the API.
        {
            let mut guard = lock(&child);
            match guard.as_mut() {
                Some(ch) => match ch.try_wait() {
                    Ok(Some(status)) => {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        drop(guard);
                        on_event(EngineEvent::Exited {
                            message: format!("sing-box exited ({status})"),
                        });
                        return;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        guard.take();
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        drop(guard);
                        on_event(EngineEvent::Exited {
                            message: "sing-box exited".to_string(),
                        });
                        return;
                    }
                },
                None => {
                    drop(guard);
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    on_event(EngineEvent::Exited {
                        message: "sing-box exited".to_string(),
                    });
                    return;
                }
            }
        }
        if let Ok(totals) = read_connections(api_port) {
            let now = Instant::now();
            let (up_bps, down_bps) = match prev {
                Some((pt, pu, pd)) => {
                    let dt = now.duration_since(pt).as_secs_f64();
                    if dt > 0.0 {
                        (
                            (totals.upload_total.saturating_sub(pu) as f64 / dt) as u64,
                            (totals.download_total.saturating_sub(pd) as f64 / dt) as u64,
                        )
                    } else {
                        (0, 0)
                    }
                }
                None => (0, 0),
            };
            prev = Some((now, totals.upload_total, totals.download_total));
            on_event(EngineEvent::Traffic(Traffic {
                up_bps,
                down_bps,
                total_up: totals.upload_total,
                total_down: totals.download_total,
                connections: totals.connections,
            }));
            on_event(EngineEvent::Connections(totals.records.clone()));
            let deltas = diff_chain_traffic(&mut prev_conn, &totals.records);
            on_event(EngineEvent::ProfileTraffic(deltas));
        }
    }
}

// ---------------------------------------------------------------------------
// TCP latency batch

fn tcp_ping(address: &str, port: u16, timeout: Duration) -> Result<u32, String> {
    let host = address.trim();
    if host.is_empty() {
        return Err("dns".to_string());
    }
    let start = Instant::now();
    let addrs: Vec<SocketAddr> = match (host, port).to_socket_addrs() {
        Ok(iter) => iter.collect(),
        Err(_) => return Err("dns".to_string()),
    };
    if addrs.is_empty() {
        return Err("dns".to_string());
    }
    let mut last_err = "failed";
    for addr in addrs {
        let elapsed = start.elapsed();
        if elapsed >= timeout {
            return Err("timeout".to_string());
        }
        let remaining = timeout.saturating_sub(elapsed);
        match TcpStream::connect_timeout(&addr, remaining) {
            Ok(_) => {
                let ms = start.elapsed().as_millis().max(1) as u32;
                return Ok(ms);
            }
            Err(e) => {
                last_err = match e.kind() {
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timeout",
                    io::ErrorKind::ConnectionRefused => "refused",
                    _ if format!("{e}").to_ascii_lowercase().contains("timed out") => "timeout",
                    _ => "failed",
                };
                if last_err == "timeout" {
                    break;
                }
            }
        }
    }
    Err(last_err.to_string())
}

/// TCP connect latency batch with a small worker pool. Results stream through
/// `on_result(id, ms_or_short_error)`.
pub fn tcp_test<F>(
    profiles: &[(String, String, u16)],
    timeout: Duration,
    concurrency: usize,
    on_result: F,
) where
    F: Fn(&str, Result<u32, String>) + Send + Sync,
{
    if profiles.is_empty() {
        return;
    }
    let workers = concurrency.max(1).min(profiles.len());
    let next = AtomicUsize::new(0);
    let on_result = &on_result;
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some((id, address, port)) = profiles.get(idx) else {
                        break;
                    };
                    let result = tcp_ping(address, *port, timeout);
                    on_result(id, result);
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Real latency batch (transient processes)

struct ProcessGuard {
    child: Child,
    files: Vec<PathBuf>,
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
    }
}

fn reserve_ports(n: usize) -> Option<(Vec<TcpListener>, Vec<u16>)> {
    let mut listeners = Vec::with_capacity(n);
    let mut ports = Vec::with_capacity(n);
    let mut used = HashSet::new();
    let mut attempts = 0;
    while listeners.len() < n && attempts < 64 {
        attempts += 1;
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        if used.insert(port) {
            listeners.push(listener);
            ports.push(port);
        }
    }
    if listeners.len() == n {
        Some((listeners, ports))
    } else {
        None
    }
}

fn report_all<F>(profiles: &[Profile], message: &str, on_result: &F)
where
    F: Fn(&str, Result<u32, String>) + Send + Sync + ?Sized,
{
    for p in profiles {
        on_result(&p.id, Err(short(message, 100)));
    }
}

/// Clone settings for a transient probe core: keep outbound tuning/DNS/routing
/// choices, but strip features that would conflict with a live engine (TUN,
/// extra inbound ports, shared cache file).
fn probe_settings(settings: &Settings) -> Settings {
    let mut s = settings.clone();
    s.tun.enabled = false;
    s.routing.second_port = 0;
    s.routing.lan_port = 0;
    s.routing.rules.clear();
    s.routing.default_outbound = "proxy".to_string();
    s.routing.custom_ruleset_path_singbox.clear();
    s.routing.custom_ruleset_path_xray.clear();
    s.cache_file_enabled = false;
    s
}

fn real_test_singbox(
    run_dir: &Path,
    bin: &Path,
    profiles: &[Profile],
    settings: &Settings,
    concurrency: usize,
    on_result: &(dyn Fn(&str, Result<u32, String>) + Send + Sync),
) {
    let Some((listeners, ports)) = reserve_ports(2) else {
        report_all(profiles, "no free local port", on_result);
        return;
    };
    let mixed_port = ports[0];
    let api_port = ports[1];
    let opts = PoolOptions {
        mixed_port,
        api_port,
        active_tag: Some(&profiles[0].id),
        bypass_lan: false,
    };
    let probe = probe_settings(settings);
    let mut config = match build_singbox_pool_with_settings(
        profiles,
        &[],
        &opts,
        probe.sing_box_template.as_deref(),
        &probe,
    ) {
        Ok(c) => c,
        Err(e) => {
            report_all(profiles, &e.to_string(), on_result);
            return;
        }
    };
    if fs::create_dir_all(run_dir).is_err() {
        report_all(profiles, "could not create run dir", on_result);
        return;
    }
    if let Err(e) = secure_controller(&mut config, api_port) {
        report_all(profiles, &e.to_string(), on_result);
        return;
    }
    adapt_dns_for_core(&mut config, bin);
    let (config_path, log_path) = unique_test_paths(run_dir, "sing-box");
    let bytes = match serde_json::to_vec_pretty(&config) {
        Ok(b) => b,
        Err(_) => {
            report_all(profiles, "could not serialize config", on_result);
            return;
        }
    };
    if write_private(&config_path, &bytes).is_err() {
        let _ = fs::remove_file(&config_path);
        report_all(profiles, "could not write test config", on_result);
        return;
    }
    let log = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            report_all(profiles, "could not write test log", on_result);
            return;
        }
    };
    let log_err = match log.try_clone() {
        Ok(f) => f,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            let _ = fs::remove_file(&log_path);
            report_all(profiles, "could not write test log", on_result);
            return;
        }
    };
    // Ports are now reserved only by our listeners; drop them right before spawn.
    drop(listeners);
    let child = match Command::new(bin)
        .arg("run")
        .arg("-c")
        .arg(&config_path)
        .current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .spawn()
    {
        Ok(c) => c,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            let _ = fs::remove_file(&log_path);
            report_all(profiles, "could not start sing-box", on_result);
            return;
        }
    };
    let mut guard = ProcessGuard {
        child,
        files: vec![config_path, log_path],
    };
    let deadline = Instant::now() + Duration::from_millis(6000);
    let mut ready = false;
    while Instant::now() < deadline {
        match guard.child.try_wait() {
            Ok(Some(_)) => break,
            Err(_) => break,
            Ok(None) => {}
        }
        if tcp_open(mixed_port) && api_ready(api_port) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !ready {
        let log_hint = guard
            .files
            .get(1)
            .map(|p| tail_of_file(p, 3))
            .unwrap_or_default();
        let msg = if log_hint.contains("no core log output") || log_hint.is_empty() {
            "sing-box test pool failed to start".to_string()
        } else {
            short(
                &format!("sing-box test pool failed to start: {log_hint}"),
                100,
            )
        };
        report_all(profiles, &msg, on_result);
        return;
    }
    let workers = if concurrency == 0 {
        settings.real_test_concurrency.max(1) as usize
    } else {
        concurrency
    }
    .max(1)
    .min(profiles.len());
    let next = AtomicUsize::new(0);
    let test_url = settings.effective_real_test_url();
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(profile) = profiles.get(idx) else {
                        break;
                    };
                    let result = api_delay(api_port, &profile.id, test_url, settings.test_timeout_ms)
                        .map_err(|e| short(&e, 100));
                    on_result(&profile.id, result);
                }
            });
        }
    });
    // guard kills the transient process and deletes the temp files.
    drop(guard);
}

fn xray_test_one(
    run_dir: &Path,
    bin: &Path,
    profile: &Profile,
    settings: &Settings,
) -> Result<u32, String> {
    let Some((listeners, ports)) = reserve_ports(1) else {
        return Err("no free local port".to_string());
    };
    let mixed_port = ports[0];
    let opts = SingleOptions { mixed_port };
    let probe = probe_settings(settings);
    let config = build_xray_config_with_settings(
        profile,
        std::slice::from_ref(profile),
        &[],
        &opts,
        probe.xray_template.as_deref(),
        &probe,
    )
    .map_err(|e| short(&e.to_string(), 100))?;
    let (config_path, log_path) = unique_test_paths(run_dir, "xray");
    let _ = fs::create_dir_all(run_dir);
    let bytes = serde_json::to_vec_pretty(&config).map_err(|_| "config error".to_string())?;
    if write_private(&config_path, &bytes).is_err() {
        let _ = fs::remove_file(&config_path);
        return Err("could not write test config".to_string());
    }
    let log = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            return Err("could not write test log".to_string());
        }
    };
    let log_err = match log.try_clone() {
        Ok(f) => f,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            let _ = fs::remove_file(&log_path);
            return Err("could not write test log".to_string());
        }
    };
    drop(listeners);
    let mut xcmd = Command::new(bin);
    xcmd.arg("run")
        .arg("-c")
        .arg(&config_path)
        .current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    let geodir = run_dir
        .parent()
        .map(|p| p.join("geo"))
        .unwrap_or_else(|| run_dir.join("geo"));
    if geodir.is_dir() {
        xcmd.env("XRAY_LOCATION_ASSET", &geodir);
    }
    let child = match xcmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            let _ = fs::remove_file(&log_path);
            return Err("could not start xray".to_string());
        }
    };
    let mut guard = ProcessGuard {
        child,
        files: vec![config_path, log_path],
    };
    let deadline = Instant::now() + Duration::from_millis(6000);
    let mut ready = false;
    while Instant::now() < deadline {
        match guard.child.try_wait() {
            Ok(Some(_)) => break,
            Err(_) => break,
            Ok(None) => {}
        }
        if tcp_open(mixed_port) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !ready {
        return Err("xray failed to start".to_string());
    }
    let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{mixed_port}"))
        .map_err(|_| "proxy setup failed".to_string())?;
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(settings.test_timeout_ms as u64))
        .build()
        .map_err(|_| "http client failed".to_string())?;
    let started = Instant::now();
    let result = match client.get(settings.effective_real_test_url()).send() {
        Ok(resp) => {
            if resp.status().is_success() {
                Ok(started.elapsed().as_millis().max(1) as u32)
            } else {
                Err("failed".to_string())
            }
        }
        Err(e) => {
            if e.is_timeout() {
                Err("timeout".to_string())
            } else {
                Err("failed".to_string())
            }
        }
    };
    drop(guard);
    result
}

/// Run real-delay tests on transient cores without touching any live engine.
///
/// sing-box-supported profiles use a transient pool + Clash delay API;
/// xray-required profiles use a transient Xray single + proxied HTTP GET.
/// Unsupported profiles report `Err("unsupported")`.
pub fn real_test(
    run_dir: &Path,
    profiles: &[Profile],
    settings: &Settings,
    opts: RealTestOptions<'_>,
) {
    let mut sbox: Vec<Profile> = Vec::new();
    let mut xray: Vec<Profile> = Vec::new();
    for source in profiles {
        let mut p = source.clone();
        if p.id.trim().is_empty() {
            p.id = p.compute_id();
        } else {
            p.id = p.id.trim().to_string();
        }
        if sing_box_supported(&p).is_ok() {
            sbox.push(p);
        } else if xray_required(&p) && xray_supported(&p).is_ok() {
            xray.push(p);
        } else {
            (opts.on_result)(&p.id, Err("unsupported".to_string()));
        }
    }

    // The two core families use separate transient processes and ports, so both phases
    // run side by side; a mixed batch then costs the slower phase, not their sum.
    let run_sbox = || {
        if sbox.is_empty() {
            return;
        }
        match find_core(CoreKind::SingBox, settings) {
            Err(_) => {
                for p in &sbox {
                    (opts.on_result)(&p.id, Err("sing-box not found".to_string()));
                }
            }
            Ok(bin) => {
                real_test_singbox(
                    run_dir,
                    &bin,
                    &sbox,
                    settings,
                    opts.concurrency,
                    opts.on_result,
                );
            }
        }
    };

    let run_xray = || {
        if xray.is_empty() {
            return;
        }
        match find_core(CoreKind::Xray, settings) {
            Err(_) => {
                for p in &xray {
                    (opts.on_result)(&p.id, Err("xray not found".to_string()));
                }
            }
            Ok(bin) => {
                let workers = if opts.concurrency == 0 {
                    settings.real_test_concurrency.max(1) as usize
                } else {
                    opts.concurrency
                }
                .max(1)
                .min(xray.len());
                let next = AtomicUsize::new(0);
                let on_result = opts.on_result;
                thread::scope(|scope| {
                    for _ in 0..workers {
                        scope.spawn(|| {
                            loop {
                                let idx = next.fetch_add(1, Ordering::Relaxed);
                                let Some(profile) = xray.get(idx) else {
                                    break;
                                };
                                let result = xray_test_one(run_dir, &bin, profile, settings)
                                    .map_err(|e| short(&e, 100));
                                on_result(&profile.id, result);
                            }
                        });
                    }
                });
            }
        }
    };

    if sbox.is_empty() || xray.is_empty() {
        run_sbox();
        run_xray();
    } else {
        thread::scope(|scope| {
            scope.spawn(run_sbox);
            scope.spawn(run_xray);
        });
    }
}

impl Engine {
    /// Convenience wrapper around [`real_test`] using this engine's run dir.
    /// Does not stop or modify the live child process.
    pub fn real_test(&self, profiles: &[Profile], settings: &Settings, opts: RealTestOptions<'_>) {
        real_test(&self.run_dir, profiles, settings, opts);
    }
}

// ---------------------------------------------------------------------------
// Speed and UDP measurement batches (transient per-profile cores)

struct TransientSingle {
    _guard: ProcessGuard,
    mixed_port: u16,
}

fn start_transient_single(
    run_dir: &Path,
    profile: &Profile,
    settings: &Settings,
    sing_box_bin: Option<&Path>,
    xray_bin: Option<&Path>,
) -> Result<TransientSingle, String> {
    let core = if sing_box_supported(profile).is_ok() {
        CoreKind::SingBox
    } else if xray_required(profile) && xray_supported(profile).is_ok() {
        CoreKind::Xray
    } else {
        return Err("unsupported".to_string());
    };
    let bin = match core {
        CoreKind::SingBox => sing_box_bin.ok_or_else(|| "sing-box not found".to_string())?,
        CoreKind::Xray => xray_bin.ok_or_else(|| "xray not found".to_string())?,
    };
    let Some((listeners, ports)) = reserve_ports(1) else {
        return Err("no free local port".to_string());
    };
    let mixed_port = ports[0];
    let opts = SingleOptions { mixed_port };
    let probe = probe_settings(settings);
    let mut config = match core {
        CoreKind::SingBox => build_singbox_single_with_settings(
            profile,
            &opts,
            probe.sing_box_template.as_deref(),
            &probe,
        ),
        CoreKind::Xray => build_xray_config_with_settings(
            profile,
            std::slice::from_ref(profile),
            &[],
            &opts,
            probe.xray_template.as_deref(),
            &probe,
        ),
    }
    .map_err(|e| short(&e.to_string(), 100))?;
    fs::create_dir_all(run_dir).map_err(|_| "could not create run dir".to_string())?;
    if core == CoreKind::SingBox {
        adapt_dns_for_core(&mut config, bin);
    }
    let (config_path, log_path) = unique_test_paths(run_dir, core.label());
    let bytes = serde_json::to_vec_pretty(&config).map_err(|_| "config error".to_string())?;
    if write_private(&config_path, &bytes).is_err() {
        let _ = fs::remove_file(&config_path);
        return Err("could not write test config".to_string());
    }
    let log = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            return Err("could not write test log".to_string());
        }
    };
    let log_err = match log.try_clone() {
        Ok(f) => f,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            let _ = fs::remove_file(&log_path);
            return Err("could not write test log".to_string());
        }
    };
    drop(listeners);
    let mut cmd = Command::new(bin);
    cmd.arg("run")
        .arg("-c")
        .arg(&config_path)
        .current_dir(run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    if core == CoreKind::Xray {
        let geodir = run_dir
            .parent()
            .map(|p| p.join("geo"))
            .unwrap_or_else(|| run_dir.join("geo"));
        if geodir.is_dir() {
            cmd.env("XRAY_LOCATION_ASSET", &geodir);
        }
    }
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            let _ = fs::remove_file(&config_path);
            let _ = fs::remove_file(&log_path);
            return Err(format!("could not start {}", core.label()));
        }
    };
    let mut guard = ProcessGuard {
        child,
        files: vec![config_path, log_path],
    };
    let deadline = Instant::now() + Duration::from_millis(6000);
    let mut ready = false;
    while Instant::now() < deadline {
        match guard.child.try_wait() {
            Ok(Some(_)) => break,
            Err(_) => break,
            Ok(None) => {}
        }
        if tcp_open(mixed_port) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !ready {
        let log_hint = guard
            .files
            .get(1)
            .map(|p| tail_of_file(p, 3))
            .unwrap_or_default();
        return Err(if log_hint.contains("no core log output") || log_hint.is_empty() {
            format!("{} test core failed to start", core.label())
        } else {
            short(
                &format!("{} test core failed to start: {log_hint}", core.label()),
                100,
            )
        });
    }
    Ok(TransientSingle {
        _guard: guard,
        mixed_port,
    })
}

fn speed_test_one(
    run_dir: &Path,
    profile: &Profile,
    settings: &Settings,
    sing_box_bin: Option<&Path>,
    xray_bin: Option<&Path>,
) -> Result<SpeedSample, String> {
    let url = settings.speed_test_url.trim();
    if url.is_empty() {
        return Err("no speed test URL".to_string());
    }
    let proxy = start_transient_single(run_dir, profile, settings, sing_box_bin, xray_bin)?;
    let timeout =
        Duration::from_millis(settings.speed_test_timeout_ms.clamp(500, 60_000) as u64);
    let max_bytes = page_size_bytes_from_kb(settings.speed_test_page_size_kb);
    let proxy_url = format!("http://127.0.0.1:{}", proxy.mixed_port);
    let result = measure_download_speed(Some(&proxy_url), url, timeout, max_bytes);
    drop(proxy);
    result.map_err(|e| short(&e, 100))
}

fn udp_test_one(
    run_dir: &Path,
    profile: &Profile,
    settings: &Settings,
    target: &UdpTarget,
    sing_box_bin: Option<&Path>,
    xray_bin: Option<&Path>,
) -> Result<u32, String> {
    let proxy = start_transient_single(run_dir, profile, settings, sing_box_bin, xray_bin)?;
    let timeout = Duration::from_millis(settings.test_timeout_ms.clamp(500, 60_000) as u64);
    let proxy_addr = format!("127.0.0.1:{}", proxy.mixed_port);
    let result = socks5_udp_probe(&proxy_addr, target, timeout);
    drop(proxy);
    result.map_err(|e| short(&e, 100))
}

fn normalize_test_profiles(
    profiles: &[Profile],
) -> (Vec<Profile>, Vec<(String, &'static str)>) {
    let mut supported = Vec::new();
    let mut unsupported = Vec::new();
    for source in profiles {
        let mut p = source.clone();
        if p.id.trim().is_empty() {
            p.id = p.compute_id();
        } else {
            p.id = p.id.trim().to_string();
        }
        if sing_box_supported(&p).is_ok()
            || (xray_required(&p) && xray_supported(&p).is_ok())
        {
            supported.push(p);
        } else {
            unsupported.push((p.id, "unsupported"));
        }
    }
    (supported, unsupported)
}

/// Measure download speed for each profile through an isolated transient core.
///
/// Never touches the live engine: each profile runs in its own temporary
/// process on reserved free ports, and its config/log files are removed when
/// the worker finishes. `concurrency == 0` uses
/// `Settings::mixed_concurrency_count`.
pub fn speed_test(
    run_dir: &Path,
    profiles: &[Profile],
    settings: &Settings,
    concurrency: usize,
    on_result: &(dyn Fn(&str, Result<SpeedSample, String>) + Send + Sync),
) {
    let (list, unsupported) = normalize_test_profiles(profiles);
    for (id, msg) in unsupported {
        on_result(&id, Err(msg.to_string()));
    }
    if list.is_empty() {
        return;
    }
    let sing = find_core(CoreKind::SingBox, settings).ok();
    let xray = find_core(CoreKind::Xray, settings).ok();
    let configured = if concurrency == 0 {
        settings.mixed_concurrency_count.max(1) as usize
    } else {
        concurrency
    };
    let workers = configured.max(1).min(list.len());
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(profile) = list.get(idx) else {
                        break;
                    };
                    let result = speed_test_one(
                        run_dir,
                        profile,
                        settings,
                        sing.as_deref(),
                        xray.as_deref(),
                    );
                    on_result(&profile.id, result);
                }
            });
        }
    });
}

/// Measure UDP delay to `Settings::udp_test_target` through each profile's
/// isolated transient core using SOCKS5 UDP ASSOCIATE. `concurrency == 0` uses
/// `Settings::mixed_concurrency_count`.
pub fn udp_test(
    run_dir: &Path,
    profiles: &[Profile],
    settings: &Settings,
    concurrency: usize,
    on_result: &(dyn Fn(&str, Result<u32, String>) + Send + Sync),
) {
    let (list, unsupported) = normalize_test_profiles(profiles);
    let target = match parse_udp_target(&settings.udp_test_target) {
        Ok(t) => t,
        Err(e) => {
            let msg = short(&e, 100);
            for (id, _) in &unsupported {
                on_result(id, Err(msg.clone()));
            }
            for p in &list {
                on_result(&p.id, Err(msg.clone()));
            }
            return;
        }
    };
    for (id, msg) in unsupported {
        on_result(&id, Err(msg.to_string()));
    }
    if list.is_empty() {
        return;
    }
    let sing = find_core(CoreKind::SingBox, settings).ok();
    let xray = find_core(CoreKind::Xray, settings).ok();
    let configured = if concurrency == 0 {
        settings.mixed_concurrency_count.max(1) as usize
    } else {
        concurrency
    };
    let workers = configured.max(1).min(list.len());
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(profile) = list.get(idx) else {
                        break;
                    };
                    let result = udp_test_one(
                        run_dir,
                        profile,
                        settings,
                        &target,
                        sing.as_deref(),
                        xray.as_deref(),
                    );
                    on_result(&profile.id, result);
                }
            });
        }
    });
}

impl Engine {
    /// Convenience wrapper around [`speed_test`] using this engine's run dir.
    pub fn speed_test(
        &self,
        profiles: &[Profile],
        settings: &Settings,
        concurrency: usize,
        on_result: &(dyn Fn(&str, Result<SpeedSample, String>) + Send + Sync),
    ) {
        speed_test(&self.run_dir, profiles, settings, concurrency, on_result);
    }

    /// Convenience wrapper around [`udp_test`] using this engine's run dir.
    pub fn udp_test(
        &self,
        profiles: &[Profile],
        settings: &Settings,
        concurrency: usize,
        on_result: &(dyn Fn(&str, Result<u32, String>) + Send + Sync),
    ) {
        udp_test(&self.run_dir, profiles, settings, concurrency, on_result);
    }
}

// ---------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bifrost-engine-test-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_fake_bin(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn free_port() -> u16 {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        l.local_addr().unwrap().port()
    }

    fn reserve_ports(n: usize) -> (Vec<TcpListener>, Vec<u16>) {
        super::reserve_ports(n).expect("free local ports")
    }

    // Serialize live engine tests so port reservations from parallel tests
    // cannot steal each other's ports.
    static LIVE_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn discovery_order_explicit_env_path_v2rayn_system() {
        let base = temp_dir("discover");
        let explicit = base.join("explicit-sing-box");
        let env_bin = base.join("env-sing-box");
        let path_bin = base.join("pathbin/sing_box");
        let v2n = base.join("home/.local/share/v2rayN/bin/sing_box/sing-box");
        let sys = base.join("sys/sing-box");
        write_fake_bin(&explicit);
        write_fake_bin(&env_bin);
        write_fake_bin(&path_bin);
        write_fake_bin(&v2n);
        write_fake_bin(&sys);

        let path_var = std::ffi::OsString::from(format!("{}", base.join("pathbin").display()));
        let home = base.join("home");
        let system_dirs = [base.join("sys")];

        // Explicit path wins when executable and is an error when invalid.
        let explicit_str = explicit.to_string_lossy().to_string();
        let input = DiscoveryInputs {
            explicit: &explicit_str,
            env_override: Some(env_bin.as_os_str()),
            path_var: Some(&path_var),
            home: Some(&home),
            system_dirs: &system_dirs,
        };
        assert_eq!(discover_core(CoreKind::SingBox, &input).unwrap(), explicit);

        let bad_explicit = base.join("missing-bin");
        let bad_str = bad_explicit.to_string_lossy().to_string();
        let bad_input = DiscoveryInputs {
            explicit: &bad_str,
            env_override: Some(env_bin.as_os_str()),
            path_var: Some(&path_var),
            home: Some(&home),
            system_dirs: &system_dirs,
        };
        assert!(matches!(
            discover_core(CoreKind::SingBox, &bad_input),
            Err(EngineError::NotFound(_))
        ));

        // Empty explicit falls through to env.
        let input = DiscoveryInputs {
            explicit: "   ",
            env_override: Some(env_bin.as_os_str()),
            path_var: Some(&path_var),
            home: Some(&home),
            system_dirs: &system_dirs,
        };
        assert_eq!(discover_core(CoreKind::SingBox, &input).unwrap(), env_bin);

        // Invalid env falls through to PATH.
        let missing_env = base.join("nope");
        let input = DiscoveryInputs {
            explicit: "",
            env_override: Some(missing_env.as_os_str()),
            path_var: Some(&path_var),
            home: Some(&home),
            system_dirs: &system_dirs,
        };
        assert_eq!(discover_core(CoreKind::SingBox, &input).unwrap(), path_bin);

        // Empty PATH falls through to v2rayN dirs.
        let empty_path = std::ffi::OsString::from("");
        let input = DiscoveryInputs {
            explicit: "",
            env_override: None,
            path_var: Some(&empty_path),
            home: Some(&home),
            system_dirs: &system_dirs,
        };
        assert_eq!(discover_core(CoreKind::SingBox, &input).unwrap(), v2n);

        // No home falls through to system dirs.
        let input = DiscoveryInputs {
            explicit: "",
            env_override: None,
            path_var: Some(&empty_path),
            home: None,
            system_dirs: &system_dirs,
        };
        assert_eq!(discover_core(CoreKind::SingBox, &input).unwrap(), sys);

        // Nothing found -> NotFound.
        let none_dirs: [PathBuf; 0] = [];
        let input = DiscoveryInputs {
            explicit: "",
            env_override: None,
            path_var: Some(&empty_path),
            home: None,
            system_dirs: &none_dirs,
        };
        assert!(matches!(
            discover_core(CoreKind::Xray, &input),
            Err(EngineError::NotFound(_))
        ));

        // Non-executable file is ignored.
        let non_exec = base.join("non-exec");
        fs::write(&non_exec, b"not a program").unwrap();
        fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o644)).unwrap();
        let non_exec_str = non_exec.to_string_lossy().to_string();
        let input = DiscoveryInputs {
            explicit: &non_exec_str,
            env_override: None,
            path_var: Some(&empty_path),
            home: None,
            system_dirs: &none_dirs,
        };
        assert!(discover_core(CoreKind::Xray, &input).is_err());

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn engine_and_backend_are_send() {
        fn assert_send<T: Send>() {}
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send::<Engine>();
        assert_send_sync::<crate::backend::Backend>();
        assert_send_sync::<crate::engine::CoreAvailability>();
    }

    #[test]
    fn core_kind_labels() {
        assert_eq!(CoreKind::SingBox.label(), "sing-box");
        assert_eq!(CoreKind::Xray.label(), "Xray");
        assert_eq!(CoreKind::SingBox.to_string(), "sing-box");
        assert_eq!(CoreKind::Xray.to_string(), "Xray");
    }

    #[test]
    fn tcp_test_reports_ok_refused_dns_and_unknown_ids() {
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let open_port = listener.local_addr().unwrap().port();
        // Keep accepting in the background so the connect completes.
        thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                drop(stream);
            }
        });
        let dead_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let items = vec![
            ("ok".to_string(), "127.0.0.1".to_string(), open_port),
            ("refused".to_string(), "127.0.0.1".to_string(), closed_port),
            ("dns".to_string(), "invalid host name".to_string(), 443),
        ];
        let results = Mutex::new(std::collections::HashMap::new());
        let seen = AtomicUsize::new(0);
        tcp_test(&items, Duration::from_secs(2), 8, |id, res| {
            seen.fetch_add(1, Ordering::SeqCst);
            results.lock().unwrap().insert(id.to_string(), res);
        });
        assert_eq!(seen.load(Ordering::SeqCst), 3);
        let map = results.into_inner().unwrap();
        assert!(map.get("ok").unwrap().as_ref().unwrap() >= &1);
        assert_eq!(map.get("refused").unwrap().as_ref().unwrap_err(), "refused");
        assert_eq!(map.get("dns").unwrap().as_ref().unwrap_err(), "dns");
    }

    #[test]
    fn port_in_use_is_reported_before_spawn() {
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("port-in-use");
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy = listener.local_addr().unwrap().port();
        let api = free_port();
        let mut engine = Engine::new(base.join("run"), base.join("logs/core.log"));
        let profile = Profile {
            id: "p1".into(),
            protocol: crate::model::Protocol::Shadowsocks,
            address: "127.0.0.1".into(),
            port: 9,
            method: Some("aes-256-gcm".into()),
            password: Some("pw".into()),
            ..Profile::default()
        };
        let opts = PoolOptions {
            mixed_port: busy,
            api_port: api,
            active_tag: Some("p1"),
            bypass_lan: true,
        };
        let err = engine
            .start_pool(
                &[profile],
                &opts,
                Path::new("/nonexistent/sing-box"),
                Duration::from_millis(200),
                Box::new(|_| {}),
            )
            .unwrap_err();
        assert!(matches!(err, EngineError::PortInUse(p) if p == busy));
        assert!(err.to_string().contains("already in use"));
        drop(listener);
        let _ = fs::remove_dir_all(base);
    }

    fn live_sing_box() -> Option<PathBuf> {
        find_core(CoreKind::SingBox, &Settings::default()).ok()
    }

    fn live_xray() -> Option<PathBuf> {
        find_core(CoreKind::Xray, &Settings::default()).ok()
    }

    fn synthetic_ss(id: &str, port: u16) -> Profile {
        Profile {
            id: id.into(),
            protocol: crate::model::Protocol::Shadowsocks,
            address: "127.0.0.1".into(),
            port,
            method: Some("aes-256-gcm".into()),
            password: Some("synthetic-password".into()),
            remarks: id.into(),
            ..Profile::default()
        }
    }

    #[test]
    fn live_pool_start_switch_traffic_and_stop() {
        let Some(bin) = live_sing_box() else {
            eprintln!("skipping live pool test: sing-box not found");
            return;
        };
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("live-pool");
        let (listeners, ports) = reserve_ports(3);
        let mixed = ports[0];
        let api = ports[1];
        let closed = ports[2];
        let a = synthetic_ss("p-a", closed);
        let b = synthetic_ss("p-b", closed.saturating_add(1));
        let events: Arc<Mutex<Vec<EngineEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = events.clone();
        let mut engine = Engine::new(base.join("run"), base.join("logs/core.log"));
        let opts = PoolOptions {
            mixed_port: mixed,
            api_port: api,
            active_tag: Some("p-a"),
            bypass_lan: true,
        };
        drop(listeners);
        let info = engine
            .start_pool(
                &[a, b],
                &opts,
                &bin,
                Duration::from_secs(5),
                Box::new(move |ev| {
                    ev_clone.lock().unwrap().push(ev);
                }),
            )
            .expect("sing-box pool should start");
        let pid = info.pid;
        assert_eq!(info.mixed_port, mixed);
        assert_eq!(info.api_port, Some(api));
        assert!(tcp_open(mixed));
        assert!(engine.is_running());
        assert_eq!(engine.current_kind(), Some(CoreKind::SingBox));
        assert!(engine.is_pool());

        // Clash API /proxies answers without env proxy interference.
        let unauthorized = reqwest::blocking::Client::builder().no_proxy().build().unwrap()
            .get(format!("http://127.0.0.1:{api}/proxies")).send().unwrap();
        assert_eq!(unauthorized.status(), reqwest::StatusCode::UNAUTHORIZED);
        let client = http_client(api, Duration::from_secs(2)).unwrap();
        let proxies_text = client
            .get(format!("http://127.0.0.1:{api}/proxies"))
            .send()
            .unwrap()
            .text()
            .unwrap();
        let proxies: serde_json::Value = serde_json::from_str(&proxies_text).unwrap();
        assert!(proxies["proxies"]["proxy"]["all"].as_array().is_some());

        // Switch selector to the second tag.
        engine.pool_switch(api, "p-b").unwrap();
        // Invalid tag produces a non-2xx error.
        assert!(engine.pool_switch(api, "does-not-exist").is_err());

        // /connections parses totals.
        let totals = read_connections(api).unwrap();
        assert_eq!(totals.connections, 0);
        // api_delay on an unreachable server fails quickly (timeout or failed).
        match api_delay(api, "p-a", "http://127.0.0.1:1/", 500) {
            Ok(ms) => assert!(ms >= 1),
            Err(e) => assert!(e == "timeout" || e == "failed", "unexpected error {e}"),
        }

        // Wait for at least one traffic sample.
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, EngineEvent::Traffic(_)))
            {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, EngineEvent::Traffic(_)))
        );

        engine.stop();
        assert!(!engine.is_running());
        assert!(!tcp_open(mixed));
        // Child pid must be gone (killed + reaped).
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && Path::new(&format!("/proc/{pid}")).exists() {
            thread::sleep(Duration::from_millis(25));
        }
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "sing-box child should be reaped"
        );
        // stop is idempotent.
        engine.stop();
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn live_xray_start_and_stop() {
        let Some(bin) = live_xray() else {
            eprintln!("skipping live xray test: xray not found");
            return;
        };
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("live-xray");
        let (listeners, ports) = reserve_ports(2);
        let mixed = ports[0];
        let closed = ports[1];
        let profile = Profile {
            id: "p-socks".into(),
            protocol: crate::model::Protocol::Socks,
            address: "127.0.0.1".into(),
            port: closed,
            network: "tcp".into(),
            ..Profile::default()
        };
        let mut engine = Engine::new(base.join("run"), base.join("logs/core.log"));
        drop(listeners);
        engine
            .start_xray_single(
                &profile,
                &SingleOptions { mixed_port: mixed },
                &bin,
                Duration::from_secs(5),
            )
            .expect("xray should start with a socks outbound");
        assert!(tcp_open(mixed));
        assert!(engine.is_running());
        assert_eq!(engine.current_kind(), Some(CoreKind::Xray));
        assert!(!engine.is_pool());
        engine.stop();
        assert!(!tcp_open(mixed));
        assert!(!engine.is_running());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn live_custom_config_start_and_stop() {
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("live-custom");
        let sing = live_sing_box();
        let xray = live_xray();
        if sing.is_none() && xray.is_none() {
            eprintln!("skipping live custom test: no cores found");
            return;
        }
        let closed = free_port();
        let sing_cfg = format!(
            r#"{{"outbounds":[{{"type":"socks","tag":"proxy","server":"127.0.0.1","server_port":{closed}}}]}}"#
        );
        let xray_cfg = format!(
            r#"{{"outbounds":[{{"protocol":"socks","tag":"proxy","settings":{{"address":"127.0.0.1","port":{closed}}}}}]}}"#
        );
        let make = |raw: String, id: &str| Profile {
            id: id.into(),
            protocol: crate::model::Protocol::Custom,
            remarks: "Custom".into(),
            raw_config: Some(raw),
            ..Profile::default()
        };
        let mut engine = Engine::new(base.join("run"), base.join("logs/core.log"));
        if let Some(bin) = sing {
            let (listeners, ports) = reserve_ports(1);
            drop(listeners);
            let opts = SingleOptions { mixed_port: ports[0] };
            engine
                .start_custom(
                    &make(sing_cfg, "p-custom-sb"),
                    CoreKind::SingBox,
                    &opts,
                    None,
                    &bin,
                    Duration::from_secs(5),
                )
                .expect("custom sing-box config should start");
            assert!(tcp_open(ports[0]));
            assert_eq!(engine.current_kind(), Some(CoreKind::SingBox));
            engine.stop();
            assert!(!tcp_open(ports[0]));
        }
        if let Some(bin) = xray {
            let (listeners, ports) = reserve_ports(1);
            drop(listeners);
            let opts = SingleOptions { mixed_port: ports[0] };
            engine
                .start_custom(
                    &make(xray_cfg, "p-custom-xr"),
                    CoreKind::Xray,
                    &opts,
                    None,
                    &bin,
                    Duration::from_secs(5),
                )
                .expect("custom xray config should start");
            assert!(tcp_open(ports[0]));
            assert_eq!(engine.current_kind(), Some(CoreKind::Xray));
            engine.stop();
            assert!(!tcp_open(ports[0]));
        }
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn live_real_test_on_synthetic_unreachable_profiles_returns_errors() {
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("live-real-synthetic");
        let closed = free_port();
        let profiles = vec![
            synthetic_ss("p-real-a", closed),
            Profile {
                id: "p-real-wg".into(),
                protocol: crate::model::Protocol::WireGuard,
                address: "127.0.0.1".into(),
                port: 51820,
                ..Profile::default()
            },
        ];
        let settings = Settings {
            test_url: "http://127.0.0.1:1/".into(),
            test_timeout_ms: 500,
            ..Settings::default()
        };
        let results = Mutex::new(std::collections::HashMap::new());
        real_test(
            &base.join("run"),
            &profiles,
            &settings,
            RealTestOptions {
                concurrency: 0,
                on_result: &|id, res| {
                    results.lock().unwrap().insert(id.to_string(), res);
                },
            },
        );
        let map = results.into_inner().unwrap();
        assert!(map.get("p-real-a").unwrap().is_err());
        assert_eq!(
            map.get("p-real-wg").unwrap().as_ref().unwrap_err(),
            "unsupported"
        );
        // Temp test config files are cleaned up.
        if let Ok(entries) = fs::read_dir(base.join("run")) {
            let leftovers: Vec<_> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("test-"))
                .collect();
            assert!(leftovers.is_empty(), "leftover test files: {leftovers:?}");
        }
        let _ = fs::remove_dir_all(base);
    }
    #[test]
    fn live_speed_and_udp_probes_use_isolated_transient_configs() {
        let Some(bin) = live_sing_box() else {
            eprintln!("skipping live probe test: sing-box not found");
            return;
        };
        let _ = bin;
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("live-probes");
        let closed = free_port();
        let profiles = vec![synthetic_ss("p-probe", closed)];
        let mut routing = crate::model::RoutingSettings::default();
        routing.rules.push(crate::model::RoutingRule::new("Force direct", "direct"));
        routing.default_outbound = "direct".into();
        routing.second_port = 21812;
        routing.lan_port = 21813;
        let settings = Settings {
            speed_test_url: "http://127.0.0.1:1/".into(),
            speed_test_timeout_ms: 500,
            speed_test_page_size_kb: 16,
            test_timeout_ms: 500,
            udp_test_target: "ntp:127.0.0.1:1".into(),
            mixed_concurrency_count: 1,
            tun: crate::model::TunSettings {
                enabled: true,
                ..Default::default()
            },
            routing,
            ..Settings::default()
        };
        // TUN + extra ports + direct routing are stripped from probe configs, so
        // the transient sing-box starts and routes through the profile only.
        let speed_results = Mutex::new(std::collections::HashMap::new());
        super::speed_test(&base.join("run"), &profiles, &settings, 0, &|id, res| {
            speed_results
                .lock()
                .unwrap()
                .insert(id.to_string(), res.map(|s| s.bytes_per_sec));
        });
        assert!(speed_results
            .lock()
            .unwrap()
            .get("p-probe")
            .unwrap()
            .is_err());
        let udp_results = Mutex::new(std::collections::HashMap::new());
        super::udp_test(&base.join("run"), &profiles, &settings, 0, &|id, res| {
            udp_results.lock().unwrap().insert(id.to_string(), res);
        });
        assert!(udp_results
            .lock()
            .unwrap()
            .get("p-probe")
            .unwrap()
            .is_err());
        let leftovers: Vec<_> = fs::read_dir(base.join("run"))
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with("test-"))
                    .collect()
            })
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "leftover test files: {leftovers:?}");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn speed_and_udp_tests_report_unsupported_and_validation_errors() {
        let base = temp_dir("speed-udp-unsupported");
        let run = base.join("run");
        let unsupported = vec![Profile {
            id: "p-wg".into(),
            protocol: crate::model::Protocol::WireGuard,
            address: "203.0.113.9".into(),
            port: 51820,
            remarks: "WG unsupported".into(),
            ..Profile::default()
        }];
        let settings = Settings::default();
        let speed_results = Mutex::new(std::collections::HashMap::new());
        super::speed_test(&run, &unsupported, &settings, 0, &|id, res| {
            speed_results
                .lock()
                .unwrap()
                .insert(id.to_string(), res.map(|s| s.bytes_per_sec));
        });
        assert_eq!(
            speed_results
                .lock()
                .unwrap()
                .get("p-wg")
                .unwrap()
                .as_ref()
                .unwrap_err(),
            "unsupported"
        );
        let udp_results = Mutex::new(std::collections::HashMap::new());
        super::udp_test(&run, &unsupported, &settings, 0, &|id, res| {
            udp_results.lock().unwrap().insert(id.to_string(), res);
        });
        assert_eq!(
            udp_results
                .lock()
                .unwrap()
                .get("p-wg")
                .unwrap()
                .as_ref()
                .unwrap_err(),
            "unsupported"
        );

        // Supported profile with empty speed URL / invalid UDP target fails before spawning.
        let supported = vec![synthetic_ss("p-ss", 9)];
        let no_url = Settings {
            speed_test_url: String::new(),
            ..Settings::default()
        };
        let res = Mutex::new(std::collections::HashMap::new());
        super::speed_test(&run, &supported, &no_url, 0, &|id, r| {
            res.lock().unwrap().insert(id.to_string(), r);
        });
        assert_eq!(
            res.lock()
                .unwrap()
                .get("p-ss")
                .unwrap()
                .as_ref()
                .unwrap_err(),
            "no speed test URL"
        );
        let bad_udp = Settings {
            udp_test_target: "bad".into(),
            ..Settings::default()
        };
        let res = Mutex::new(std::collections::HashMap::new());
        super::udp_test(&run, &supported, &bad_udp, 0, &|id, r| {
            res.lock().unwrap().insert(id.to_string(), r);
        });
        let err = res.lock().unwrap().get("p-ss").unwrap().as_ref().unwrap_err().clone();
        assert!(err.contains("port"), "unexpected error {err}");

        // No temp test files or dirs are left behind when nothing spawned.
        let leftovers: Vec<_> = fs::read_dir(&run)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "leftover test files: {leftovers:?}");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn connections_parse_and_chain_deltas() {
        let body = r#"{
            "uploadTotal": 300,
            "downloadTotal": 900,
            "connections": [
                {"id":"c1","chains":["proxy","p-one"],"upload":100,"download":400},
                {"id":"c2","chains":["proxy","Group","p-two"],"upload":50,"download":200}
            ]
        }"#;
        let totals = parse_connections_body(body).unwrap();
        assert_eq!(totals.upload_total, 300);
        assert_eq!(totals.download_total, 900);
        assert_eq!(totals.connections, 2);
        assert_eq!(totals.records.len(), 2);
        assert_eq!(totals.records[1].chains, vec!["proxy", "Group", "p-two"]);

        let mut prev = HashMap::new();
        let first = diff_chain_traffic(&mut prev, &totals.records);
        assert_eq!(first.len(), 3);
        assert!(first.contains(&("p-one".to_string(), 100, 400)));
        assert!(first.contains(&("Group".to_string(), 50, 200)));
        assert!(first.contains(&("p-two".to_string(), 50, 200)));

        // Same records again -> no deltas.
        let second = diff_chain_traffic(&mut prev, &totals.records);
        assert!(second.is_empty());

        // c1 grows, c2 closes, c3 opens.
        let next = vec![
            ConnectionRecord { id: "c1".into(), chains: vec!["proxy".into(), "p-one".into()], upload: 160, download: 500, ..Default::default() },
            ConnectionRecord { id: "c3".into(), chains: vec!["proxy".into(), "p-three".into()], upload: 10, download: 20, ..Default::default() },
        ];
        let third = diff_chain_traffic(&mut prev, &next);
        assert!(third.contains(&("p-one".to_string(), 60, 100)));
        assert!(third.contains(&("p-three".to_string(), 10, 20)));
        assert!(!prev.contains_key("c2"));
        assert_eq!(prev.get("c1"), Some(&(160, 500)));
    }


    #[test]
    fn connections_metadata_and_proxies_parse() {
        let body = r#"{
            "uploadTotal": 10,
            "downloadTotal": 20,
            "connections": [
                {
                    "id": "c1",
                    "chains": ["proxy", "tokyo"],
                    "upload": 10,
                    "download": 20,
                    "rule": "DomainSuffix",
                    "rulePayload": "example.net",
                    "start": "2026-01-01T00:00:00Z",
                    "metadata": {
                        "network": "tcp",
                        "host": "www.example.net",
                        "destinationIP": "203.0.113.10",
                        "destinationPort": "443",
                        "process": "curl"
                    }
                },
                {
                    "id": "c2",
                    "chains": ["proxy", "direct"],
                    "upload": 0,
                    "download": 0,
                    "metadata": {"host": "", "destinationIP": "198.51.100.1", "destinationPort": 53, "network": "udp"}
                }
            ]
        }"#;
        let totals = parse_connections_body(body).unwrap();
        let r = &totals.records[0];
        assert_eq!(r.host, "www.example.net");
        assert_eq!(r.destination_ip, "203.0.113.10");
        assert_eq!(r.destination_port, 443);
        assert_eq!(r.network, "tcp");
        assert_eq!(r.rule, "DomainSuffix");
        assert_eq!(r.rule_payload, "example.net");
        assert_eq!(r.start, "2026-01-01T00:00:00Z");
        assert_eq!(r.process, "curl");
        assert_eq!(totals.records[1].destination_port, 53);
        assert_eq!(totals.records[1].network, "udp");

        let proxies = r#"{
            "proxies": {
                "proxy": {"type": "Selector", "now": "tokyo", "all": ["tokyo", "osaka", "direct"]},
                "auto": {"type": "URLTest", "now": "osaka", "all": ["tokyo", "osaka"]},
                "tokyo": {"type": "VLESS", "alive": true, "history": [{"delay": 42}]},
                "osaka": {"type": "VMess", "alive": false, "history": [{"delay": 0}]},
                "direct": {"type": "Direct"}
            }
        }"#;
        let groups = parse_proxies_body(proxies).unwrap();
        assert_eq!(groups.len(), 2);
        let selector = groups.iter().find(|g| g.name == "proxy").unwrap();
        assert_eq!(selector.kind, "Selector");
        assert_eq!(selector.now, "tokyo");
        assert_eq!(selector.members.len(), 3);
        assert!(selector.members[0].now);
        assert_eq!(selector.members[0].delay_ms, Some(42));
        assert_eq!(selector.members[1].alive, Some(false));
        assert!(parse_proxies_body("{}").is_err());
    }

    #[test]
    fn clash_api_switch_close_proxies_against_local_mock() {
        use std::sync::Mutex as StdMutex;
        let seen: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen_srv = seen.clone();
        let srv = thread::spawn(move || {
            // Expect four requests: PUT proxies, GET proxies, DELETE connection, DELETE all.
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("").to_string();
                seen_srv.lock().unwrap().push(first.clone());
                let (status, body) = if first.starts_with("PUT /proxies/") {
                    ("204 No Content", String::new())
                } else if first.starts_with("GET /proxies") {
                    (
                        "200 OK",
                        r#"{"proxies":{"proxy":{"type":"Selector","now":"b","all":["a","b"]},"a":{"type":"VLESS"},"b":{"type":"VMess"}}}"#.to_string(),
                    )
                } else if first.starts_with("DELETE /connections/conn%2F1") {
                    ("204 No Content", String::new())
                } else if first.starts_with("DELETE /connections") {
                    ("204 No Content", String::new())
                } else {
                    ("404 Not Found", String::new())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        switch_proxy(port, "proxy", "b").unwrap();
        let groups = read_proxies(port).unwrap();
        assert_eq!(groups[0].now, "b");
        close_connection(port, "conn/1").unwrap();
        close_all_connections(port).unwrap();
        srv.join().unwrap();
        let lines = seen.lock().unwrap().clone();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "PUT /proxies/proxy HTTP/1.1");
        assert_eq!(lines[1], "GET /proxies HTTP/1.1");
        assert_eq!(lines[2], "DELETE /connections/conn%2F1 HTTP/1.1");
        assert_eq!(lines[3], "DELETE /connections HTTP/1.1");
        // Error status is reported.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener.local_addr().unwrap().port();
        let srv2 = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        assert!(close_connection(port2, "missing").is_err());
        srv2.join().unwrap();
    }

    #[test]
    fn log_tail_and_clear_helpers() {
        let dir = std::env::temp_dir().join(format!("bifrost-logtest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("logs/core.log");
        assert_eq!(read_log_tail(&path, 10, 4096).unwrap(), "");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        fs::write(&path, content).unwrap();
        let tail = read_log_tail(&path, 5, 4096).unwrap();
        assert_eq!(tail, "line 16\nline 17\nline 18\nline 19\nline 20");
        // Byte limit trims from the middle of a line to the next full line.
        let tail_small = read_log_tail(&path, 100, 32).unwrap();
        assert!(tail_small.starts_with("line "));
        assert!(tail_small.ends_with("line 20"));
        clear_log_file(&path).unwrap();
        assert_eq!(read_log_tail(&path, 10, 4096).unwrap(), "");
        clear_log_file(&path).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }


    #[test]
    fn log_filtering_regex_and_literal_fallback() {
        let lines: Vec<String> = vec![
            "[10:00:00] Connected to Tokyo".into(),
            "[10:00:01] inbound/vless: error timeout".into(),
            "[10:00:02] outbound/direct: dns query".into(),
        ];
        let (all, err) = filter_log_lines(&lines, "");
        assert_eq!(all.len(), 3);
        assert!(err.is_none());
        let (errs, err) = filter_log_lines(&lines, "ERROR|warn");
        assert_eq!(errs.len(), 1);
        assert!(err.is_none());
        let (fallback, err) = filter_log_lines(&lines, "[10:00:01");
        assert!(err.is_some());
        assert_eq!(fallback.len(), 1);
        assert!(fallback[0].contains("error timeout"));
    }

}
