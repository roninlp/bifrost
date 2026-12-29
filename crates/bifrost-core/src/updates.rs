//! Non-blocking-friendly (blocking functions intended for worker threads) update checks for the
//! app and proxy cores, plus safe download/verify/install helpers.
//!
//! All network access is explicit (only called from an Update / Check action) and every feed
//! URL is configurable in [`crate::model::UpdateSettings`]. Errors never include query strings
//! or credentials from URLs.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::engine::CoreKind;
use crate::model::UpdateSettings;

pub const MAX_RELEASE_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const DEFAULT_ASSET_MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    /// Optional GitHub digest field, e.g. `sha256:abcd...`.
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: String,
    pub prerelease: bool,
    pub draft: bool,
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub newer: bool,
    pub url: String,
    pub notes: String,
    pub prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreUpdateInfo {
    pub kind: CoreKind,
    pub current_version: Option<String>,
    pub latest_version: String,
    pub newer: bool,
    pub url: String,
    pub notes: String,
    pub prerelease: bool,
    pub asset: Option<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedCore {
    pub path: PathBuf,
    pub asset_name: String,
    pub bytes: u64,
    pub sha256: String,
}

fn short_err(e: reqwest::Error) -> String {
    let text = e.without_url().to_string().replace(['\n', '\r'], " ");
    if text.chars().count() > 160 {
        let cut: String = text.chars().take(159).collect();
        format!("{cut}…")
    } else {
        text
    }
}

fn short_text(s: &str, max: usize) -> String {
    let clean = s.trim().replace(['\n', '\r'], " ");
    if clean.chars().count() <= max {
        clean
    } else {
        let cut: String = clean.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Parse one GitHub release object (`tag_name`/`version`, assets, prerelease, ...).
pub fn parse_release_object(value: &serde_json::Value) -> Result<ReleaseInfo, String> {
    if !value.is_object() {
        return Err("release feed is not a JSON object".to_string());
    }
    let tag = value
        .get("tag_name")
        .or_else(|| value.get("version"))
        .or_else(|| value.get("tag"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        return Err("release feed has no tag_name/version".to_string());
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if version.is_empty() {
        return Err("release version is empty".to_string());
    }
    let mut assets = Vec::new();
    if let Some(items) = value.get("assets").and_then(|v| v.as_array()) {
        for item in items {
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let url = item
                .get("browser_download_url")
                .or_else(|| item.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if name.trim().is_empty() || url.trim().is_empty() {
                continue;
            }
            assets.push(ReleaseAsset {
                name: name.trim().to_string(),
                browser_download_url: url.trim().to_string(),
                size: item.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                digest: item
                    .get("digest")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            });
        }
    }
    Ok(ReleaseInfo {
        tag_name: tag,
        version,
        name: value
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        body: value
            .get("body")
            .or_else(|| value.get("notes"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        html_url: value
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        published_at: value
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        prerelease: value
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        draft: value.get("draft").and_then(|v| v.as_bool()).unwrap_or(false),
        assets,
    })
}

/// Parse either a single release object or a releases list (GitHub `/releases`), selecting the
/// newest non-draft release honouring the prerelease channel.
pub fn parse_release_feed(body: &str, include_prerelease: bool) -> Result<ReleaseInfo, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("invalid update feed JSON: {e}"))?;
    match &value {
        serde_json::Value::Array(items) => {
            let mut releases: Vec<ReleaseInfo> = Vec::new();
            for item in items {
                if let Ok(rel) = parse_release_object(item)
                    && !rel.draft
                    && (include_prerelease || !rel.prerelease)
                {
                    releases.push(rel);
                }
            }
            if releases.is_empty() {
                return Err(if include_prerelease {
                    "no releases found in feed".to_string()
                } else {
                    "no stable releases found in feed".to_string()
                });
            }
            // GitHub lists newest first; prefer the first entry (stable or prerelease per filter).
            Ok(releases.remove(0))
        }
        serde_json::Value::Object(_) => {
            let rel = parse_release_object(&value)?;
            if rel.draft {
                return Err("latest release is a draft".to_string());
            }
            if rel.prerelease && !include_prerelease {
                return Err("latest release is a pre-release (enable pre-releases to use it)".to_string());
            }
            Ok(rel)
        }
        _ => Err("update feed must be a JSON object or array".to_string()),
    }
}

/// Feed URL for the selected channel: GitHub's `/releases/latest` endpoint cannot return
/// pre-releases, so requesting pre-releases switches to `/releases?per_page=10`.
pub fn feed_url(url: &str, include_prerelease: bool) -> String {
    let trimmed = url.trim();
    if include_prerelease
        && let Some(base) = trimmed.strip_suffix("/releases/latest")
    {
        return format!("{base}/releases?per_page=10");
    }
    trimmed.to_string()
}

fn client(timeout: Duration, proxy_url: Option<&str>) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(format!("Bifrost/{}", app_version()));
    if let Some(proxy) = proxy_url.map(str::trim).filter(|p| !p.is_empty()) {
        let p = if proxy.contains("://") {
            proxy.to_string()
        } else {
            format!("http://{proxy}")
        };
        let proxy = reqwest::Proxy::all(&p).map_err(|e| format!("invalid proxy: {e}"))?;
        builder = builder.proxy(proxy);
    } else {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| short_err(e))
}

fn validate_http_url(raw: &str) -> Result<(), String> {
    let u = url::Url::parse(raw.trim()).map_err(|e| format!("invalid URL: {e}"))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err("URL must be http(s) with a host".to_string());
    }
    Ok(())
}

/// Fetch a release feed. Blocking: call from a worker thread, never the UI loop.
pub fn fetch_release(
    url: &str,
    include_prerelease: bool,
    proxy_url: Option<&str>,
) -> Result<ReleaseInfo, String> {
    let raw = url.trim();
    if raw.is_empty() {
        return Err("update URL is not configured".to_string());
    }
    validate_http_url(raw)?;
    let target = feed_url(raw, include_prerelease);
    let c = client(Duration::from_secs(12), proxy_url)?;
    let resp = c.get(&target).send().map_err(|e| {
        if e.is_timeout() {
            "update check timed out".to_string()
        } else {
            format!("update check failed: {}", short_err(e))
        }
    })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("update check failed: HTTP {}", status.as_u16()));
    }
    let mut body = String::new();
    let mut reader = resp.take((MAX_RELEASE_BODY_BYTES + 1) as u64);
    reader
        .read_to_string(&mut body)
        .map_err(|e| format!("failed to read update feed: {e}"))?;
    if body.len() > MAX_RELEASE_BODY_BYTES {
        return Err("update feed response is too large".to_string());
    }
    parse_release_feed(&body, include_prerelease)
}

/// Compare two version strings (`1.2.10` > `1.2.9`, leading `v` ignored, build metadata ignored,
/// pre-releases sort before the matching release).
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    fn parse(v: &str) -> (Vec<u64>, Option<String>) {
        let core = v.trim().trim_start_matches(['v', 'V']);
        let mut parts = core.splitn(2, '+');
        let without_build = parts.next().unwrap_or("");
        let mut pre_parts = without_build.splitn(2, '-');
        let numbers = pre_parts.next().unwrap_or("");
        let pre = pre_parts.next().map(str::to_string);
        let nums: Vec<u64> = numbers
            .split('.')
            .map(|seg| {
                let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse::<u64>().unwrap_or(0)
            })
            .collect();
        (nums, pre)
    }
    let (a, ap) = parse(candidate);
    let (b, bp) = parse(current);
    let len = a.len().max(b.len());
    for i in 0..len {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        if av != bv {
            return av > bv;
        }
    }
    match (ap, bp) {
        (None, Some(_)) => true,  // release > pre-release
        (Some(_), None) => false, // pre-release < release
        (Some(a), Some(b)) => a > b,
        (None, None) => false,
    }
}

/// Check the app release feed against the compiled version.
pub fn check_app_update(
    settings: &UpdateSettings,
    proxy_url: Option<&str>,
) -> Result<AppUpdateInfo, String> {
    let url = settings.app_update_url.trim();
    if url.is_empty() {
        return Err("App update URL is not configured".to_string());
    }
    let release = fetch_release(
        url,
        settings.include_prerelease,
        if settings.use_proxy { proxy_url } else { None },
    )?;
    let current = app_version().to_string();
    let newer = is_newer_version(&release.version, &current);
    Ok(AppUpdateInfo {
        current_version: current,
        latest_version: release.version,
        newer,
        url: release.html_url,
        notes: short_text(&release.body, 600),
        prerelease: release.prerelease,
    })
}

pub fn core_update_url<'a>(settings: &'a UpdateSettings, kind: CoreKind) -> &'a str {
    match kind {
        CoreKind::SingBox => settings.sing_box_update_url.as_str(),
        CoreKind::Xray => settings.xray_update_url.as_str(),
    }
}

fn os_tokens(os: &str) -> &'static [&'static str] {
    match os {
        "linux" => &["linux"],
        "windows" => &["windows", "win"],
        "macos" => &["darwin", "macos", "osx"],
        _ => &[],
    }
}

/// Select the release asset matching the running platform and core.
pub fn release_asset_for_core(
    kind: CoreKind,
    assets: &[ReleaseAsset],
    os: &str,
    arch: &str,
) -> Option<ReleaseAsset> {
    let os_any = os_tokens(os);
    if os_any.is_empty() {
        return None;
    }
    let mut candidates: Vec<&ReleaseAsset> = assets
        .iter()
        .filter(|a| {
            let n = a.name.to_ascii_lowercase();
            if n.ends_with(".sha256")
                || n.ends_with(".sha512")
                || n.ends_with(".sig")
                || n.ends_with(".asc")
                || n.ends_with(".txt")
                || n.contains("checksum")
            {
                return false;
            }
            if !os_any.iter().any(|t| n.contains(&format!("-{t}-")) || n.contains(&format!("-{t}.")) || n.starts_with(&format!("{t}-"))) {
                return false;
            }
            match kind {
                CoreKind::SingBox => match arch {
                    "x86_64" => n.contains("amd64") || n.contains("x86_64"),
                    "aarch64" => n.contains("arm64") || n.contains("aarch64"),
                    "x86" => n.contains("386") || n.contains("i386"),
                    "arm" => n.contains("armv7") || (n.contains("arm") && !n.contains("arm64")),
                    _ => false,
                },
                CoreKind::Xray => match arch {
                    "x86_64" => (n.contains("-64.") || n.contains("-64-") || n.ends_with("-64")) && !n.contains("arm"),
                    "aarch64" => n.contains("arm64-v8a") || n.contains("arm64"),
                    "x86" => (n.contains("-32.") || n.contains("-32-") || n.ends_with("-32")) && !n.contains("arm"),
                    "arm" => n.contains("arm32") || n.contains("armv7"),
                    _ => false,
                },
            }
        })
        .collect();
    // Prefer archives over bare binaries (both are accepted by prepare_core_binary).
    candidates.sort_by_key(|a| {
        let n = a.name.to_ascii_lowercase();
        if n.ends_with(".tar.gz") || n.ends_with(".tgz") || n.ends_with(".zip") {
            0
        } else {
            1
        }
    });
    candidates.first().map(|a| (*a).clone())
}

/// Check a core's latest release against an optional installed version string.
pub fn check_core_update(
    settings: &UpdateSettings,
    kind: CoreKind,
    current_version: Option<&str>,
    proxy_url: Option<&str>,
) -> Result<CoreUpdateInfo, String> {
    let url = core_update_url(settings, kind);
    if url.trim().is_empty() {
        return Err(format!("{} update URL is not configured", kind.label()));
    }
    let release = fetch_release(
        url,
        settings.include_prerelease,
        if settings.use_proxy { proxy_url } else { None },
    )?;
    let asset = release_asset_for_core(
        kind,
        &release.assets,
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    let newer = match current_version {
        Some(cur) => is_newer_version(&release.version, cur),
        None => true,
    };
    Ok(CoreUpdateInfo {
        kind,
        current_version: current_version.map(str::to_string),
        latest_version: release.version,
        newer,
        url: release.html_url,
        notes: short_text(&release.body, 600),
        prerelease: release.prerelease,
        asset,
    })
}

// ---------------------------------------------------------------------------
// Minimal SHA-256 (FIPS 180-4) for optional digest checks without extra dependencies.

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
    0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
    0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
    0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
    0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
    0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total.wrapping_mul(8);
        let mut pad = vec![0x80u8];
        let rem = (self.buf_len + 1) % 64;
        let zeros = if rem <= 56 { 56 - rem } else { 120 - rem };
        pad.extend(std::iter::repeat_n(0u8, zeros));
        pad.extend_from_slice(&bit_len.to_be_bytes());
        let total = self.total;
        self.update(&pad);
        self.total = total;
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

/// Lowercase hex SHA-256 of bytes.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    let out = h.finalize();
    let mut s = String::with_capacity(64);
    for b in out {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn safe_asset_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_control)
    {
        return Err("unsafe asset file name".to_string());
    }
    Ok(trimmed.to_string())
}

/// Download a core release asset into `updates_dir` (created if missing), verifying an optional
/// `sha256:` digest from the release metadata. Blocking: run on a worker thread.
#[allow(clippy::too_many_arguments)]
pub fn download_core_asset(
    asset: &ReleaseAsset,
    proxy_url: Option<&str>,
    updates_dir: &Path,
    max_bytes: u64,
) -> Result<DownloadedCore, String> {
    validate_http_url(&asset.browser_download_url)?;
    let asset_name = safe_asset_name(&asset.name)?;
    fs::create_dir_all(updates_dir).map_err(|e| format!("could not create updates folder: {e}"))?;
    let dest = updates_dir.join(&asset_name);
    let part = updates_dir.join(format!("{asset_name}.part"));
    let mut resp = client(Duration::from_secs(60), proxy_url)?
        .get(asset.browser_download_url.trim())
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                "download timed out".to_string()
            } else {
                format!("download failed: {}", short_err(e))
            }
        })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("download failed: HTTP {}", status.as_u16()));
    }
    let expected = asset
        .digest
        .as_deref()
        .map(|d| d.trim().to_ascii_lowercase())
        .and_then(|d| d.strip_prefix("sha256:").map(str::to_string));
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&part)
        .map_err(|e| format!("could not write download: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&part, fs::Permissions::from_mode(0o600));
    }
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = resp
            .read(&mut buf)
            .map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            let _ = fs::remove_file(&part);
            return Err(format!(
                "download exceeds {} MB limit",
                max_bytes / (1024 * 1024)
            ));
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("could not write download: {e}"))?;
    }
    file.flush().ok();
    drop(file);
    if total == 0 {
        let _ = fs::remove_file(&part);
        return Err("downloaded file is empty".to_string());
    }
    let digest = sha256_file(&part)?;
    if let Some(expected) = expected
        && expected != digest
    {
        let _ = fs::remove_file(&part);
        return Err("checksum mismatch for downloaded asset".to_string());
    }
    fs::rename(&part, &dest).map_err(|e| format!("could not finalize download: {e}"))?;
    Ok(DownloadedCore {
        path: dest,
        asset_name,
        bytes: total,
        sha256: digest,
    })
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("could not read download: {e}"))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let out = h.finalize();
    let mut s = String::with_capacity(64);
    for b in out {
        s.push_str(&format!("{b:02x}"));
    }
    Ok(s)
}

/// Extract the core binary from a downloaded archive (`.tar.gz`/`.tgz`/`.zip` via system
/// `tar`/`unzip`) or accept a bare binary. Returns the path to the extracted executable.
pub fn prepare_core_binary(downloaded: &Path, kind: CoreKind, work_dir: &Path) -> Result<PathBuf, String> {
    if !downloaded.is_file() {
        return Err("downloaded file not found".to_string());
    }
    fs::create_dir_all(work_dir).map_err(|e| format!("could not create extract folder: {e}"))?;
    let lower = downloaded
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let archive = lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".zip");
    if !archive {
        let dest = work_dir.join(binary_name(kind));
        fs::copy(downloaded, &dest).map_err(|e| format!("could not copy binary: {e}"))?;
        return Ok(dest);
    }
    if lower.ends_with(".zip") {
        let status = Command::new("unzip")
            .arg("-o")
            .arg("-q")
            .arg(downloaded)
            .arg("-d")
            .arg(work_dir)
            .status()
            .map_err(|e| format!("could not run unzip: {e}"))?;
        if !status.success() {
            return Err("unzip failed to extract the core archive".to_string());
        }
    } else {
        let status = Command::new("tar")
            .arg("-xzf")
            .arg(downloaded)
            .arg("-C")
            .arg(work_dir)
            .status()
            .map_err(|e| format!("could not run tar: {e}"))?;
        if !status.success() {
            return Err("tar failed to extract the core archive".to_string());
        }
    }
    let wanted = [
        binary_name(kind).to_string(),
        format!("{}.exe", binary_name(kind)),
    ];
    find_file_named(work_dir, &wanted)
        .ok_or_else(|| format!("{} binary not found in archive", kind.label()))
}

fn binary_name(kind: CoreKind) -> &'static str {
    match kind {
        CoreKind::SingBox => "sing-box",
        CoreKind::Xray => "xray",
    }
}

fn find_file_named(dir: &Path, wanted: &[String]) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let entries = fs::read_dir(&cur).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && wanted.iter().any(|w| w.eq_ignore_ascii_case(name))
            {
                return Some(path);
            }
        }
    }
    None
}

/// Explicitly install a prepared binary over `target_path` (atomic rename, executable bit on
/// Unix, previous binary backed up to `<target>.bak`). Never called automatically by updates.
pub fn install_core_binary(prepared: &Path, target_path: &Path) -> Result<(), String> {
    if !prepared.is_file() {
        return Err("prepared binary not found".to_string());
    }
    let meta = fs::metadata(prepared).map_err(|e| format!("could not read binary: {e}"))?;
    if meta.len() == 0 {
        return Err("prepared binary is empty".to_string());
    }
    if target_path.is_dir() {
        return Err("target path is a directory".to_string());
    }
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("could not create core folder: {e}"))?;
    let tmp = parent.join(format!(
        ".{}.new",
        target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("core")
    ));
    fs::copy(prepared, &tmp).map_err(|e| format!("could not stage binary: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("could not mark binary executable: {e}"))?;
    }
    if target_path.exists() {
        let backup = target_path.with_extension("bak");
        let _ = fs::copy(target_path, &backup);
    }
    fs::rename(&tmp, target_path).map_err(|e| format!("could not replace binary: {e}"))?;
    Ok(())
}

/// Version line from a core's `version` command output.
pub fn parse_core_version_output(kind: CoreKind, text: &str) -> Result<String, String> {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if first.is_empty() {
        return Err(format!("{} did not report a version", kind.label()));
    }
    for token in first.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-' && c != '+');
        if cleaned.chars().any(|c| c.is_ascii_digit())
            && cleaned.chars().any(|c| c == '.')
            && cleaned.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
        {
            return Ok(cleaned.trim_end_matches('.').to_string());
        }
    }
    Err(format!("could not parse {} version output", kind.label()))
}

/// Run `<core> version` and parse the version string.
pub fn core_version(kind: CoreKind, bin: &Path) -> Result<String, String> {
    if !bin.is_file() {
        return Err(format!("{} binary not found", kind.label()));
    }
    let output = Command::new(bin)
        .arg("version")
        .output()
        .map_err(|e| format!("failed to run {}: {}", kind.label(), e))?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() && text.trim().is_empty() {
        return Err(format!("{} version exited with {}", kind.label(), output.status));
    }
    parse_core_version_output(kind, &text)
}

/// Default folder for downloaded core assets under the config directory.
pub fn updates_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("updates")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn release_json() -> &'static str {
        r#"{
          "tag_name": "v1.4.2",
          "name": "Bifrost 1.4.2",
          "body": "Fixes and improvements",
          "html_url": "https://example.test/releases/v1.4.2",
          "published_at": "2026-01-02T00:00:00Z",
          "prerelease": false,
          "draft": false,
          "assets": [
            {"name": "sing-box-1.13.19-linux-amd64.tar.gz", "browser_download_url": "https://example.test/sb.tar.gz", "size": 12345, "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
            {"name": "sing-box-1.13.19-windows-amd64.zip", "browser_download_url": "https://example.test/sb.zip", "size": 12345},
            {"name": "checksums.txt", "browser_download_url": "https://example.test/checksums.txt", "size": 10}
          ]
        }"#
    }

    #[test]
    fn parse_release_feed_object_and_list() {
        let rel = parse_release_feed(release_json(), false).unwrap();
        assert_eq!(rel.tag_name, "v1.4.2");
        assert_eq!(rel.version, "1.4.2");
        assert_eq!(rel.assets.len(), 3);
        assert_eq!(rel.assets[0].digest.as_deref(), Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        let list = r#"[
            {"tag_name":"v2.0.0-beta.1","prerelease":true,"assets":[]},
            {"tag_name":"v1.5.0","prerelease":false,"assets":[]}
        ]"#;
        assert_eq!(parse_release_feed(list, false).unwrap().version, "1.5.0");
        assert_eq!(parse_release_feed(list, true).unwrap().version, "2.0.0-beta.1");
        assert!(parse_release_feed("{}", false).is_err());
        assert!(parse_release_feed("[]", false).is_err());
        assert!(parse_release_feed("not json", false).is_err());
        let pre_only = r#"{"tag_name":"v1.0.0-rc1","prerelease":true,"assets":[]}"#;
        assert!(parse_release_feed(pre_only, false).is_err());
    }

    #[test]
    fn version_comparison_and_feed_url() {
        assert!(is_newer_version("1.2.10", "1.2.9"));
        assert!(!is_newer_version("1.2.9", "1.2.10"));
        assert!(!is_newer_version("v1.2.0", "1.2.0"));
        assert!(is_newer_version("v2.0.0", "1.9.9"));
        assert!(is_newer_version("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer_version("1.0.0-rc.1", "1.0.0"));
        assert_eq!(
            feed_url("https://api.github.com/repos/a/b/releases/latest", true),
            "https://api.github.com/repos/a/b/releases?per_page=10"
        );
        assert_eq!(
            feed_url("https://api.github.com/repos/a/b/releases/latest", false),
            "https://api.github.com/repos/a/b/releases/latest"
        );
        assert_eq!(feed_url("https://feed.example/releases/latest", true), "https://feed.example/releases?per_page=10");
    }

    #[test]
    fn asset_selection_per_core_and_platform() {
        let rel = parse_release_feed(release_json(), false).unwrap();
        let linux = release_asset_for_core(CoreKind::SingBox, &rel.assets, "linux", "x86_64").unwrap();
        assert!(linux.name.ends_with("linux-amd64.tar.gz"));
        let win = release_asset_for_core(CoreKind::SingBox, &rel.assets, "windows", "x86_64").unwrap();
        assert!(win.name.ends_with("windows-amd64.zip"));
        assert!(release_asset_for_core(CoreKind::SingBox, &rel.assets, "macos", "aarch64").is_none());

        let xray = vec![
            ReleaseAsset { name: "Xray-linux-64.zip".into(), browser_download_url: "https://example.test/x1".into(), size: 1, digest: None },
            ReleaseAsset { name: "Xray-linux-arm64-v8a.zip".into(), browser_download_url: "https://example.test/x2".into(), size: 1, digest: None },
            ReleaseAsset { name: "Xray-windows-64.zip".into(), browser_download_url: "https://example.test/x3".into(), size: 1, digest: None },
            ReleaseAsset { name: "Xray-macos-arm64-v8a.zip".into(), browser_download_url: "https://example.test/x4".into(), size: 1, digest: None },
        ];
        assert_eq!(release_asset_for_core(CoreKind::Xray, &xray, "linux", "x86_64").unwrap().name, "Xray-linux-64.zip");
        assert_eq!(release_asset_for_core(CoreKind::Xray, &xray, "linux", "aarch64").unwrap().name, "Xray-linux-arm64-v8a.zip");
        assert_eq!(release_asset_for_core(CoreKind::Xray, &xray, "windows", "x86_64").unwrap().name, "Xray-windows-64.zip");
        assert_eq!(release_asset_for_core(CoreKind::Xray, &xray, "macos", "aarch64").unwrap().name, "Xray-macos-arm64-v8a.zip");
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn version_output_parsing() {
        assert_eq!(
            parse_core_version_output(CoreKind::SingBox, "sing-box version 1.13.19\n\nEnvironment: go1.25").unwrap(),
            "1.13.19"
        );
        assert_eq!(
            parse_core_version_output(CoreKind::Xray, "Xray 26.7.28 (Xray, Penetrates Everything.) Custom (go1.25.1)").unwrap(),
            "26.7.28"
        );
        assert!(parse_core_version_output(CoreKind::Xray, "").is_err());
    }

    fn spawn_once(status: &'static str, body: &'static str) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (format!("http://{addr}/feed"), handle)
    }

    #[test]
    fn mock_http_feed_check_and_download_verify() {
        let (url, handle) = spawn_once("200 OK", release_json());
        let mut settings = UpdateSettings::default();
        settings.app_update_url = url;
        let info = check_app_update(&settings, None).unwrap();
        assert_eq!(info.latest_version, "1.4.2");
        assert!(info.newer);
        handle.join().unwrap();

        // HTTP error is reported without network details leaking.
        let (url, handle) = spawn_once("404 Not Found", "{\"message\":\"Not Found\"}");
        let mut settings = UpdateSettings::default();
        settings.app_update_url = url;
        let err = check_app_update(&settings, None).unwrap_err();
        assert!(err.contains("404"), "{err}");
        handle.join().unwrap();

        // Offline/invalid URL fails cleanly.
        let mut settings = UpdateSettings::default();
        settings.app_update_url = String::new();
        assert!(check_app_update(&settings, None).is_err());

        // Download with digest verification.
        let payload = b"fake-binary-content";
        let digest = format!("sha256:{}", sha256_hex(payload));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.write_all(payload);
                }
            }
        });
        let dir = std::env::temp_dir().join(format!("bifrost-upd-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let asset = ReleaseAsset {
            name: "sing-box-test".into(),
            browser_download_url: format!("http://{addr}/asset"),
            size: payload.len() as u64,
            digest: Some(digest),
        };
        let got = download_core_asset(&asset, None, &dir, 1024 * 1024).unwrap();
        assert_eq!(got.bytes, payload.len() as u64);
        assert_eq!(fs::read(&got.path).unwrap(), payload);

        // Bad digest removes the partial file and errors.
        let mut bad = asset.clone();
        bad.name = "bad.bin".into();
        bad.digest = Some(format!("sha256:{}", "0".repeat(64)));
        let err = download_core_asset(&bad, None, &dir, 1024 * 1024).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(!dir.join("bad.bin").exists());
        assert!(!dir.join("bad.bin.part").exists());
        srv.join().unwrap();

        // Install copies to target and backs up previous binary.
        let target = dir.join("bin/sing-box");
        let prepared = dir.join("prepared/sing-box");
        fs::create_dir_all(prepared.parent().unwrap()).unwrap();
        fs::write(&prepared, b"new-binary").unwrap();
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"old-binary").unwrap();
        install_core_binary(&prepared, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new-binary");
        assert_eq!(fs::read(target.with_extension("bak")).unwrap(), b"old-binary");
        // Bare binary prepare copies into work dir.
        let work = dir.join("work");
        let prepared2 = prepare_core_binary(&got.path, CoreKind::SingBox, &work).unwrap();
        assert_eq!(fs::read(prepared2).unwrap(), payload);
        let _ = fs::remove_dir_all(&dir);
    }
}
