//! Non-blocking-friendly (blocking functions intended for worker threads) update checks for the
//! app and proxy cores, plus safe download/verify/install helpers.
//!
//! AppImage self-updates only use the official GitHub feed. Core installs are explicit.
use ring::digest::{self, SHA256};
use std::fs::{self, File};
use std::io::{self, Seek};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tempfile::NamedTempFile;

use serde::{Deserialize, Serialize};

use crate::engine::CoreKind;
use crate::model::UpdateSettings;

pub const MAX_RELEASE_BODY_BYTES: usize = 6 * 1024 * 1024;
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
        draft: value
            .get("draft")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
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
                return Err(
                    "latest release is a pre-release (enable pre-releases to use it)".to_string(),
                );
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
    if include_prerelease && let Some(base) = trimmed.strip_suffix("/releases/latest") {
        return format!("{base}/releases?per_page=10");
    }
    trimmed.to_string()
}

fn client(
    timeout: Duration,
    proxy_url: Option<&str>,
    https_only: bool,
) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .https_only(https_only)
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(format!("Bifrost/{}", app_version()));
    if let Some(proxy) = proxy_url.map(str::trim).filter(|p| !p.is_empty()) {
        let p = if proxy.contains("://") {
            proxy.to_string()
        } else {
            format!("http://{proxy}")
        };
        let proxy =
            reqwest::Proxy::all(&p).map_err(|e| format!("invalid proxy: {}", short_err(e)))?;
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
    let c = client(
        Duration::from_secs(12),
        proxy_url,
        target.starts_with("https://"),
    )?;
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
    let version = |v: &str| semver::Version::parse(v.trim().trim_start_matches(['v', 'V']));
    if let (Ok(a), Ok(b)) = (version(candidate), version(current)) {
        return a.cmp_precedence(&b).is_gt();
    }
    // Some cores use non-SemVer, dotted versions.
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

pub(crate) fn update_proxy<'a>(
    settings: &UpdateSettings,
    proxy: Option<&'a str>,
) -> Result<Option<&'a str>, String> {
    if !settings.use_proxy {
        return Ok(None);
    }
    proxy
        .filter(|p| !p.trim().is_empty())
        .map(Some)
        .ok_or_else(|| "Connect to the local proxy first or turn off proxy updates.".into())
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
        update_proxy(settings, proxy_url)?,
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
            if n.ends_with(".dgst")
                || n.ends_with(".sha256")
                || n.ends_with(".sha512")
                || n.ends_with(".sig")
                || n.ends_with(".asc")
                || n.ends_with(".txt")
                || n.contains("checksum")
            {
                return false;
            }
            if !os_any.iter().any(|t| {
                n.contains(&format!("-{t}-"))
                    || n.contains(&format!("-{t}."))
                    || n.starts_with(&format!("{t}-"))
            }) {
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
                    "x86_64" => {
                        (n.contains("-64.") || n.contains("-64-") || n.ends_with("-64"))
                            && !n.contains("arm")
                    }
                    "aarch64" => n.contains("arm64-v8a") || n.contains("arm64"),
                    "x86" => {
                        (n.contains("-32.") || n.contains("-32-") || n.ends_with("-32"))
                            && !n.contains("arm")
                    }
                    "arm" => n.contains("arm32") || n.contains("armv7"),
                    _ => false,
                },
            }
        })
        .collect();
    // Prefer portable builds over libc- or CPU-specific variants.
    candidates.sort_by_key(|a| {
        let n = a.name.to_ascii_lowercase();
        if n.ends_with("-amd64.tar.gz")
            || n.ends_with("-arm64.tar.gz")
            || n.ends_with("-amd64.zip")
            || n.ends_with("-arm64.zip")
        {
            0
        } else if n.ends_with(".tar.gz") || n.ends_with(".tgz") || n.ends_with(".zip") {
            1
        } else {
            2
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
        update_proxy(settings, proxy_url)?,
    )?;
    let asset = release_asset_for_core(
        kind,
        &release.assets,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
    .filter(|asset| {
        let repo = match kind {
            CoreKind::SingBox => "SagerNet/sing-box",
            CoreKind::Xray => "XTLS/Xray-core",
        };
        url == core_update_url(&UpdateSettings::default(), kind)
            && expected_digest(asset).is_ok()
            && asset.browser_download_url
                == format!(
                    "https://github.com/{repo}/releases/download/{}/{}",
                    release.tag_name, asset.name
                )
    });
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
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(result, "{b:02x}").unwrap();
    }
    result
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(digest::digest(&SHA256, data).as_ref())
}

fn safe_asset_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._+".contains(&b))
        || trimmed == "."
        || trimmed.contains("..")
    {
        return Err("unsafe asset file name".to_string());
    }
    Ok(trimmed.to_string())
}

pub(crate) fn expected_digest(asset: &ReleaseAsset) -> Result<String, String> {
    asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| "Release has no valid SHA-256 digest. Installation blocked.".into())
}

fn copy_checked(
    mut reader: impl Read,
    mut writer: impl Write,
    limit: u64,
) -> Result<(u64, String), String> {
    let mut hash = digest::Context::new(&SHA256);
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|_| "Could not read the complete asset")?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err("Asset exceeds size limit".into());
        }
        hash.update(&buf[..n]);
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("Could not write asset: {e}"))?;
    }
    if total == 0 {
        return Err("Asset is empty".into());
    }
    Ok((total, hex(hash.finish().as_ref())))
}

#[derive(Default, Debug)]
pub struct Transfer {
    bytes: std::sync::atomic::AtomicU64,
    size: std::sync::atomic::AtomicU64,
    cancel: std::sync::atomic::AtomicBool,
}

impl Transfer {
    pub fn cancel(&self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn progress(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.bytes.load(Relaxed), self.size.load(Relaxed))
    }
}
struct Metered<'a, R>(R, &'a Transfer);
impl<R: Read> Read for Metered<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.cancelled() {
            return Err(io::Error::other("Cancelled"));
        }
        let n = self.0.read(buf)?;
        self.1
            .bytes
            .fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) fn download_verified(
    asset: &ReleaseAsset,
    proxy: Option<&str>,
    dir: &Path,
    limit: u64,
) -> Result<NamedTempFile, String> {
    download_tracked(asset, proxy, dir, limit, &Transfer::default())
}

pub(crate) fn download_tracked(
    asset: &ReleaseAsset,
    proxy: Option<&str>,
    dir: &Path,
    limit: u64,
    progress: &Transfer,
) -> Result<NamedTempFile, String> {
    progress
        .size
        .store(asset.size, std::sync::atomic::Ordering::Relaxed);
    if progress.cancelled() {
        return Err("Download cancelled".into());
    }
    let url = url::Url::parse(&asset.browser_download_url).map_err(|_| "Invalid asset URL")?;
    let secure = url.scheme() == "https";
    if !secure && !(cfg!(test) && url.host_str() == Some("127.0.0.1") && url.scheme() == "http") {
        return Err("Executable downloads require HTTPS".into());
    }
    expected_digest(asset)?;
    if asset.size > limit {
        return Err("Asset exceeds size limit".into());
    }
    let response = client(Duration::from_secs(120), proxy, secure)?
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(short_err)?;
    let result = stage_verified(Metered(response, progress), asset, dir, limit);
    if progress.cancelled() {
        return Err("Download cancelled".into());
    }
    result
}

pub(crate) fn stage_verified(
    reader: impl Read,
    asset: &ReleaseAsset,
    dir: &Path,
    limit: u64,
) -> Result<NamedTempFile, String> {
    let expected = expected_digest(asset)?;
    let mut file = NamedTempFile::new_in(dir)
        .map_err(|e| format!("Cannot stage update in {}: {e}", dir.display()))?;
    let (size, digest) = copy_checked(reader, &mut file, limit)?;
    if digest != expected {
        return Err("Asset checksum mismatch".into());
    }
    if asset.size != 0 && asset.size != size {
        return Err("Asset size mismatch".into());
    }
    file.as_file_mut().rewind().map_err(|e| e.to_string())?;
    Ok(file)
}

pub fn download_core_asset(
    asset: &ReleaseAsset,
    proxy_url: Option<&str>,
    updates_dir: &Path,
    max_bytes: u64,
) -> Result<DownloadedCore, String> {
    download_core_tracked(
        asset,
        proxy_url,
        updates_dir,
        max_bytes,
        &Transfer::default(),
    )
}

pub fn download_core_tracked(
    asset: &ReleaseAsset,
    proxy_url: Option<&str>,
    updates_dir: &Path,
    max_bytes: u64,
    progress: &Transfer,
) -> Result<DownloadedCore, String> {
    let asset_name = safe_asset_name(&asset.name)?;
    fs::create_dir_all(updates_dir).map_err(|e| format!("Could not create updates folder: {e}"))?;
    let file = download_tracked(asset, proxy_url, updates_dir, max_bytes, progress)?;
    let dest = updates_dir.join(&asset_name);
    let bytes = file.as_file().metadata().map_err(|e| e.to_string())?.len();
    file.persist(&dest)
        .map_err(|e| format!("Could not finalize download: {e}"))?;
    Ok(DownloadedCore {
        path: dest,
        asset_name,
        bytes,
        sha256: expected_digest(asset)?,
    })
}

pub fn binary_name(kind: CoreKind) -> &'static str {
    match kind {
        CoreKind::SingBox if cfg!(windows) => "sing-box.exe",
        CoreKind::Xray if cfg!(windows) => "xray.exe",
        CoreKind::SingBox => "sing-box",
        CoreKind::Xray => "xray",
    }
}

// Only fixed filenames may reach the filesystem. Do not unpack paths or links
// from the archive, or search old extraction directories for executables.
fn extract_core(mut file: File, name: &str, kind: CoreKind, dir: &Path) -> Result<PathBuf, String> {
    let executable = binary_name(kind);
    let allowed = match kind {
        CoreKind::SingBox => &[executable, "libcronet.so", "libcronet.dylib", "cronet.dll"][..],
        CoreKind::Xray => &[executable, "geoip.dat", "geosite.dat"][..],
    };
    let mut remaining = DEFAULT_ASSET_MAX_BYTES;
    let mut found = false;
    let mut extract = |path: &Path, reader: &mut dyn Read| -> Result<(), String> {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return Ok(());
        };
        let Some(&filename) = allowed.iter().find(|f| f.eq_ignore_ascii_case(name)) else {
            return Ok(());
        };
        let mut output = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        let (size, _) = copy_checked(reader, &mut output, remaining)?;
        remaining -= size;
        if filename == executable {
            found = true;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                output
                    .as_file()
                    .set_permissions(fs::Permissions::from_mode(0o700))
                    .map_err(|e| e.to_string())?;
            }
        }
        output.as_file().sync_all().map_err(|e| e.to_string())?;
        output
            .persist_noclobber(dir.join(filename))
            .map_err(|e| e.to_string())?;
        Ok(())
    };
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut item = archive.by_index(i).map_err(|e| e.to_string())?;
            if item.is_file()
                && !item.is_symlink()
                && let Some(path) = item.enclosed_name()
            {
                extract(&path, &mut item)?;
            }
        }
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let err = |e: io::Error| format!("Cannot read core archive: {e}");
        let decoder = flate2::read::GzDecoder::new(file).take(2 * DEFAULT_ASSET_MAX_BYTES);
        let mut archive = tar::Archive::new(decoder);
        for item in archive.entries().map_err(err)? {
            let mut item = item.map_err(err)?;
            if item.header().entry_type().is_file() {
                let path = item.path().map_err(err)?.into_owned();
                if path.components().all(|c| {
                    matches!(
                        c,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                }) {
                    extract(&path, &mut item)?;
                }
            }
        }
    } else {
        extract(Path::new(executable), &mut file)?;
    }
    if !found {
        return Err(format!("{executable} not found in archive"));
    }
    Ok(dir.join(executable))
}

pub fn prepare_core_binary(
    downloaded: &Path,
    kind: CoreKind,
    work_dir: &Path,
) -> Result<PathBuf, String> {
    fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let input = File::open(downloaded).map_err(|e| e.to_string())?;
    let name = downloaded
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Missing asset name")?;
    extract_core(input, name, kind, work_dir)
}

/// Reverify the bytes actually extracted, even when Download and Install are minutes apart.
/// Publish a fresh directory only after all required writes succeed. Existing versions stay usable.
pub fn install_downloaded_core(
    download: &DownloadedCore,
    kind: CoreKind,
    bin_dir: &Path,
) -> Result<PathBuf, String> {
    fs::create_dir_all(bin_dir).map_err(|e| e.to_string())?;
    let asset = ReleaseAsset {
        size: download.bytes,
        digest: Some(format!("sha256:{}", download.sha256)),
        ..ReleaseAsset::default()
    };
    let input = stage_verified(
        File::open(&download.path).map_err(|e| e.to_string())?,
        &asset,
        bin_dir,
        DEFAULT_ASSET_MAX_BYTES,
    )?;
    let dir = tempfile::Builder::new()
        .prefix(&format!("{}-", kind.label()))
        .tempdir_in(bin_dir)
        .map_err(|e| e.to_string())?;
    let path = extract_core(
        input.reopen().map_err(|e| e.to_string())?,
        &download.asset_name,
        kind,
        dir.path(),
    )?;
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    let _ = dir.keep();
    Ok(path)
}

pub fn install_core_binary(prepared: &Path, target: &Path) -> Result<(), String> {
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut staged = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    copy_checked(
        File::open(prepared).map_err(|e| e.to_string())?,
        &mut staged,
        DEFAULT_ASSET_MAX_BYTES,
    )?;
    replace_binary(staged, target, 0o700)
}

pub(crate) fn replace_binary(
    staged: NamedTempFile,
    target: &Path,
    _mode: u32,
) -> Result<(), String> {
    let install = || -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            staged
                .as_file()
                .set_permissions(fs::Permissions::from_mode(_mode))?;
        }
        staged.as_file().sync_all()?;
        let dir = staged.path().parent().unwrap();
        if target.try_exists()? {
            if !target.symlink_metadata()?.is_file() {
                return Err(io::Error::other("Expected a regular executable"));
            }
            let mut backup = NamedTempFile::new_in(dir)?;
            let mut old = File::open(target)?;
            io::copy(&mut old, &mut backup)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                backup
                    .as_file()
                    .set_permissions(fs::Permissions::from_mode(_mode))?;
            }
            backup.as_file().sync_all()?;
            backup.persist(target.with_added_extension("bak"))?;
        }
        staged.persist(target)?;
        Ok(())
    };
    install().map_err(|e| format!("Could not replace {}: {e}", target.display()))
}

/// Version line from a core's `version` command output.
pub fn parse_core_version_output(kind: CoreKind, text: &str) -> Result<String, String> {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return Err(format!("{} did not report a version", kind.label()));
    }
    for token in first.split_whitespace() {
        let cleaned = token
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-' && c != '+');
        if cleaned.chars().any(|c| c.is_ascii_digit())
            && cleaned.chars().any(|c| c == '.')
            && cleaned
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
        {
            return Ok(cleaned.trim_end_matches('.').to_string());
        }
    }
    Err(format!("could not parse {} version output", kind.label()))
}

/// Bound both execution time and captured output when inspecting a selected binary.
pub(crate) fn run_probe(bin: &Path, args: &[&str]) -> Result<String, String> {
    use std::{process::Stdio, thread, time::Instant};
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot run {}: {e}", bin.display()))?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                return Err(format!(
                    "{} rejected the {} probe ({status})",
                    bin.display(),
                    args[0]
                ));
            }
            let mut out = String::new();
            child
                .stdout
                .take()
                .unwrap()
                .take(16384)
                .read_to_string(&mut out)
                .map_err(|e| e.to_string())?;
            return Ok(out);
        }
        if start.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The proxy core did not respond within eight seconds".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

pub fn core_version(kind: CoreKind, bin: &Path) -> Result<String, String> {
    parse_core_version_output(kind, &run_probe(bin, &["version"])?)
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
        assert_eq!(
            rel.assets[0].digest.as_deref(),
            Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        let list = r#"[
            {"tag_name":"v2.0.0-beta.1","prerelease":true,"assets":[]},
            {"tag_name":"v1.5.0","prerelease":false,"assets":[]}
        ]"#;
        assert_eq!(parse_release_feed(list, false).unwrap().version, "1.5.0");
        assert_eq!(
            parse_release_feed(list, true).unwrap().version,
            "2.0.0-beta.1"
        );
        assert!(parse_release_feed("{}", false).is_err());
        assert!(parse_release_feed("[]", false).is_err());
        assert!(parse_release_feed("not json", false).is_err());
        let pre_only = r#"{"tag_name":"v1.0.0-rc1","prerelease":true,"assets":[]}"#;
        assert!(parse_release_feed(pre_only, false).is_err());
    }

    #[test]
    fn version_comparison_and_feed_url() {
        assert!(is_newer_version("1.2.3-beta.10", "1.2.3-beta.2"));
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
        assert_eq!(
            feed_url("https://feed.example/releases/latest", true),
            "https://feed.example/releases?per_page=10"
        );
    }

    #[test]
    fn asset_selection_per_core_and_platform() {
        let rel = parse_release_feed(release_json(), false).unwrap();
        let linux =
            release_asset_for_core(CoreKind::SingBox, &rel.assets, "linux", "x86_64").unwrap();
        assert!(linux.name.ends_with("linux-amd64.tar.gz"));
        let win =
            release_asset_for_core(CoreKind::SingBox, &rel.assets, "windows", "x86_64").unwrap();
        assert!(win.name.ends_with("windows-amd64.zip"));
        assert!(
            release_asset_for_core(CoreKind::SingBox, &rel.assets, "macos", "aarch64").is_none()
        );

        let xray = vec![
            ReleaseAsset {
                name: "Xray-linux-64.zip".into(),
                browser_download_url: "https://example.test/x1".into(),
                size: 1,
                digest: None,
            },
            ReleaseAsset {
                name: "Xray-linux-arm64-v8a.zip".into(),
                browser_download_url: "https://example.test/x2".into(),
                size: 1,
                digest: None,
            },
            ReleaseAsset {
                name: "Xray-windows-64.zip".into(),
                browser_download_url: "https://example.test/x3".into(),
                size: 1,
                digest: None,
            },
            ReleaseAsset {
                name: "Xray-macos-arm64-v8a.zip".into(),
                browser_download_url: "https://example.test/x4".into(),
                size: 1,
                digest: None,
            },
        ];
        assert_eq!(
            release_asset_for_core(CoreKind::Xray, &xray, "linux", "x86_64")
                .unwrap()
                .name,
            "Xray-linux-64.zip"
        );
        assert_eq!(
            release_asset_for_core(CoreKind::Xray, &xray, "linux", "aarch64")
                .unwrap()
                .name,
            "Xray-linux-arm64-v8a.zip"
        );
        assert_eq!(
            release_asset_for_core(CoreKind::Xray, &xray, "windows", "x86_64")
                .unwrap()
                .name,
            "Xray-windows-64.zip"
        );
        assert_eq!(
            release_asset_for_core(CoreKind::Xray, &xray, "macos", "aarch64")
                .unwrap()
                .name,
            "Xray-macos-arm64-v8a.zip"
        );
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn version_output_parsing() {
        assert_eq!(
            parse_core_version_output(
                CoreKind::SingBox,
                "sing-box version 1.13.19\n\nEnvironment: go1.25"
            )
            .unwrap(),
            "1.13.19"
        );
        assert_eq!(
            parse_core_version_output(
                CoreKind::Xray,
                "Xray 26.7.28 (Xray, Penetrates Everything.) Custom (go1.25.1)"
            )
            .unwrap(),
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
    fn cancelled_transfer_never_publishes_partial_assets() {
        let transfer = Transfer::default();
        let mut reader = Metered(&b"abcdefgh"[..], &transfer);
        let mut block = [0; 4];
        reader.read_exact(&mut block).unwrap();
        assert_eq!(transfer.progress().0, 4);
        transfer.cancel();
        assert!(reader.read_exact(&mut block).is_err());
    }

    #[test]
    fn proxy_only_updates_do_not_fall_back_to_direct() {
        let prefs = UpdateSettings {
            use_proxy: true,
            ..Default::default()
        };
        assert!(
            check_app_update(&prefs, None)
                .unwrap_err()
                .contains("proxy")
        );
        assert!(
            check_core_update(&prefs, CoreKind::Xray, None, None)
                .unwrap_err()
                .contains("proxy")
        );
    }

    #[test]
    fn install_rechecks_download_and_ignores_archive_links() {
        use zip::write::SimpleFileOptions;
        let dir = tempfile::tempdir().unwrap();
        let kind = CoreKind::Xray;
        let exe = binary_name(kind);
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        fs::write(bin.join(exe), b"previous").unwrap();
        let path = dir.path().join("release.zip");
        let archive = |link: bool| {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let opts = SimpleFileOptions::default();
            if link {
                writer.add_symlink(exe, "../untrusted", opts).unwrap();
            } else {
                writer.start_file(format!("folder/{exe}"), opts).unwrap();
                writer.write_all(b"new").unwrap();
            }
            writer.start_file("../geosite.dat", opts).unwrap();
            writer.write_all(b"invalid").unwrap();
            writer.start_file("folder/geoip.dat", opts).unwrap();
            writer.write_all(b"data").unwrap();
            writer.finish().unwrap();
            let bytes = fs::read(&path).unwrap();
            DownloadedCore {
                path: path.clone(),
                asset_name: "release.zip".into(),
                sha256: sha256_hex(&bytes),
                bytes: bytes.len() as u64,
            }
        };
        assert!(install_downloaded_core(&archive(true), kind, &bin).is_err());
        let download = archive(false);
        let new = install_downloaded_core(&download, kind, &bin).unwrap();
        assert_eq!(fs::read(&new).unwrap(), b"new");
        assert_eq!(fs::read(new.with_file_name("geoip.dat")).unwrap(), b"data");
        assert!(!new.with_file_name("geosite.dat").exists());
        assert!(!bin.join("geosite.dat").exists());
        fs::write(path, b"tampered").unwrap();
        assert!(
            install_downloaded_core(&download, kind, &bin)
                .unwrap_err()
                .contains("checksum")
        );
        assert_eq!(fs::read(bin.join(exe)).unwrap(), b"previous");
        assert_eq!(fs::read_dir(bin).unwrap().count(), 2);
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
        assert_eq!(
            fs::read(target.with_extension("bak")).unwrap(),
            b"old-binary"
        );
        // Bare binary prepare copies into work dir.
        let work = dir.join("work");
        let prepared2 = prepare_core_binary(&got.path, CoreKind::SingBox, &work).unwrap();
        assert_eq!(fs::read(prepared2).unwrap(), payload);
        let _ = fs::remove_dir_all(&dir);
    }
}
