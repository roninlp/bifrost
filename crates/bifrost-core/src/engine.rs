//! Core process supervision: sing-box pool engine and single-profile Xray engine.
//!
//! Every runtime file (configs + `core.log`) lives under the config directory
//! passed to [`Engine::new`]. Child processes always redirect stdout/stderr to
//! `core.log` so startup failures can be diagnosed from the last few lines.
//! Real-delay tests run completely separate transient processes with unique
//! config files and free ports, leaving a live engine untouched.

use crate::config::{
    PoolOptions, SingleOptions, build_singbox_pool, build_singbox_single, build_xray_single,
    sing_box_supported, xray_required, xray_supported,
};
use crate::model::{Profile, Settings};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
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
            CoreKind::SingBox => &["sing-box", "sing_box"],
            CoreKind::Xray => &["xray"],
        }
    }

    fn v2rayn_rel(self) -> &'static str {
        match self {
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
    Exited { message: String },
}

/// Core binaries discovered on this machine. `None` when unavailable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoreAvailability {
    pub sing_box: Option<PathBuf>,
    pub xray: Option<PathBuf>,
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
    /// Worker count; 0 picks the default (12 for sing-box, 6 for Xray).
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

/// Raw cumulative counters from the Clash API.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectionTotals {
    pub upload_total: u64,
    pub download_total: u64,
    pub connections: u32,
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

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    f.write_all(bytes)?;
    f.flush()
}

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

fn http_client(timeout: Duration) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new())
}

fn api_ready(api_port: u16) -> bool {
    let client = http_client(Duration::from_millis(200));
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
    let mut content = String::new();
    if let Ok(mut f) = File::open(path) {
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_ok() {
            content = String::from_utf8_lossy(&buf).into_owned();
        }
    }
    let all: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = all.len().saturating_sub(lines);
    let tail = all[start..].join("\n");
    if tail.is_empty() {
        "(no core log output)".to_string()
    } else {
        short(&tail, 800)
    }
}

/// Clash API `GET /connections`, parsed into cumulative totals.
pub fn read_connections(api_port: u16) -> Result<ConnectionTotals, EngineError> {
    let client = http_client(Duration::from_millis(800));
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
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| EngineError::Http(short(&e.to_string(), 120)))?;
    let upload_total = value
        .get("uploadTotal")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let download_total = value
        .get("downloadTotal")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let connections = value
        .get("connections")
        .and_then(|v| v.as_array())
        .map(|a| a.len() as u32)
        .unwrap_or(0);
    Ok(ConnectionTotals {
        upload_total,
        download_total,
        connections,
    })
}

/// Switch the `proxy` selector in the sing-box Clash API.
pub fn clash_switch(api_port: u16, tag: &str) -> Result<(), EngineError> {
    let client = http_client(Duration::from_secs(3));
    let url = format!("http://127.0.0.1:{api_port}/proxies/proxy");
    let body = serde_json::to_string(&json!({ "name": tag }))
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
    let client = http_client(timeout);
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
    monitor_stop: Option<Arc<AtomicBool>>,
    monitor: Option<JoinHandle<()>>,
    kind: Option<CoreKind>,
    pool: bool,
    mixed_port: Option<u16>,
    api_port: Option<u16>,
}

impl Engine {
    pub fn new(run_dir: impl Into<PathBuf>, log_file: impl Into<PathBuf>) -> Self {
        Self {
            run_dir: run_dir.into(),
            log_file: log_file.into(),
            child: Arc::new(Mutex::new(None)),
            monitor_stop: None,
            monitor: None,
            kind: None,
            pool: false,
            mixed_port: None,
            api_port: None,
        }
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
        let log = self.truncate_log()?;
        let log_err = log.try_clone()?;
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(&self.run_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));
        cmd.spawn()
            .map_err(|e| EngineError::StartFailed(format!("failed to start {label}: {e}")))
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
        let config = build_singbox_pool(profiles, opts)
            .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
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
        self.stop();
        if !port_free(opts.mixed_port) {
            return Err(EngineError::PortInUse(opts.mixed_port));
        }
        let config = build_singbox_single(profile, opts)
            .map_err(|e| EngineError::StartFailed(e.to_string()))?;
        fs::create_dir_all(&self.run_dir)?;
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
        self.stop();
        if !port_free(opts.mixed_port) {
            return Err(EngineError::PortInUse(opts.mixed_port));
        }
        let config = build_xray_single(profile, opts)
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

    /// Switch the live sing-box selector (`PUT /proxies/proxy`).
    pub fn pool_switch(&self, api_port: u16, tag: &str) -> Result<(), EngineError> {
        clash_switch(api_port, tag)
    }

    /// Kill the child (if any), join the monitor and clear status. Idempotent.
    pub fn stop(&mut self) {
        if let Some(flag) = self.monitor_stop.take() {
            flag.store(true, Ordering::SeqCst);
        }
        let child = lock(&self.child).take();
        if let Some(mut ch) = child {
            let _ = ch.kill();
            let _ = ch.wait();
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
    let config = match build_singbox_pool(profiles, &opts) {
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
    let workers = if concurrency == 0 { 12 } else { concurrency }
        .max(1)
        .min(profiles.len());
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(profile) = profiles.get(idx) else {
                        break;
                    };
                    let result = api_delay(
                        api_port,
                        &profile.id,
                        &settings.test_url,
                        settings.test_timeout_ms,
                    )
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
    let config = build_xray_single(profile, &opts).map_err(|e| short(&e.to_string(), 100))?;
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
    let result = match client.get(&settings.test_url).send() {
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
                    6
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
        let p = PathBuf::from("/home/ronin/.local/share/v2rayN/bin/sing_box/sing-box");
        crate::engine::is_executable_file(&p).then_some(p)
    }

    fn live_xray() -> Option<PathBuf> {
        let p = PathBuf::from("/home/ronin/.local/share/v2rayN/bin/xray/xray");
        crate::engine::is_executable_file(&p).then_some(p)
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
        let client = http_client(Duration::from_secs(2));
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
}
