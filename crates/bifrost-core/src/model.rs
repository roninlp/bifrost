//! Persistent data model shared by the parser, config generators, store and UI.
//!
//! Every type serializes to JSON with `#[serde(default)]` so that state files
//! written by older or newer builds keep loading when fields are added or
//! removed.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// 64-bit FNV-1a hash. Used for deterministic, dependency-free ids.
pub const fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

/// Build a stable id such as `p0123456789abcdef` or `s0123456789abcdef`.
pub fn stable_id(prefix: &str, input: &str) -> String {
    format!("{prefix}{:016x}", fnv1a64(input.as_bytes()))
}

/// Current wall clock as unix seconds (0 if the clock is before the epoch).
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Vmess,
    Vless,
    Trojan,
    Shadowsocks,
    ShadowsocksR,
    Hysteria,
    Hysteria2,
    Tuic,
    WireGuard,
    AnyTls,
    Socks,
    Http,
    Naive,
    Masque,
    Custom,
}

impl Protocol {
    /// Human readable label for chips / lists.
    pub fn label(self) -> &'static str {
        match self {
            Protocol::Vmess => "VMess",
            Protocol::Vless => "VLESS",
            Protocol::Trojan => "Trojan",
            Protocol::Shadowsocks => "Shadowsocks",
            Protocol::ShadowsocksR => "ShadowsocksR",
            Protocol::Hysteria => "Hysteria",
            Protocol::Hysteria2 => "Hysteria2",
            Protocol::Tuic => "TUIC",
            Protocol::WireGuard => "WireGuard",
            Protocol::AnyTls => "AnyTLS",
            Protocol::Socks => "SOCKS",
            Protocol::Http => "HTTP",
            Protocol::Naive => "Naive",
            Protocol::Masque => "MASQUE",
            Protocol::Custom => "Custom",
        }
    }

    /// Compact stable identifier (also used in some UI/link contexts).
    pub fn tag(self) -> &'static str {
        match self {
            Protocol::Vmess => "vmess",
            Protocol::Vless => "vless",
            Protocol::Trojan => "trojan",
            Protocol::Shadowsocks => "ss",
            Protocol::ShadowsocksR => "ssr",
            Protocol::Hysteria => "hysteria",
            Protocol::Hysteria2 => "hy2",
            Protocol::Tuic => "tuic",
            Protocol::WireGuard => "wg",
            Protocol::AnyTls => "anytls",
            Protocol::Socks => "socks",
            Protocol::Http => "http",
            Protocol::Naive => "naive",
            Protocol::Masque => "masque",
            Protocol::Custom => "custom",
        }
    }

    /// Inverse of [`Protocol::tag`], tolerating common aliases and case.
    /// Unknown tags map to [`Protocol::Custom`].
    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "vmess" => Protocol::Vmess,
            "vless" => Protocol::Vless,
            "trojan" => Protocol::Trojan,
            "ss" | "shadowsocks" => Protocol::Shadowsocks,
            "ssr" | "shadowsocksr" | "shadowsocks_r" | "shadowsocks-r" => Protocol::ShadowsocksR,
            "hysteria" | "hy" => Protocol::Hysteria,
            "hy2" | "hysteria2" => Protocol::Hysteria2,
            "tuic" => Protocol::Tuic,
            "wg" | "wireguard" | "wire_guard" | "wire-guard" => Protocol::WireGuard,
            "anytls" | "any_tls" | "any-tls" => Protocol::AnyTls,
            "socks" | "socks5" => Protocol::Socks,
            "http" | "https" => Protocol::Http,
            "naive" | "naiveproxy" | "naive+https" | "naive+quic" => Protocol::Naive,
            "masque" | "masque-http" | "masque_http" => Protocol::Masque,
            "custom" | "custom_config" | "custom-config" => Protocol::Custom,
            _ => Protocol::Custom,
        }
    }
}

/// Which proxy core should run a profile (or protocol family).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoreChoice {
    #[default]
    Auto,
    #[serde(alias = "singbox", alias = "sing_box", alias = "sing-box")]
    SingBox,
    #[serde(alias = "Xray")]
    Xray,
}

impl CoreChoice {
    pub fn label(self) -> &'static str {
        match self {
            CoreChoice::Auto => "Auto",
            CoreChoice::SingBox => "sing-box",
            CoreChoice::Xray => "Xray",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            CoreChoice::Auto => "auto",
            CoreChoice::SingBox => "sing-box",
            CoreChoice::Xray => "xray",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "sing-box" | "singbox" | "sing_box" | "sing" | "sbox" => CoreChoice::SingBox,
            "xray" | "x-ray" => CoreChoice::Xray,
            _ => CoreChoice::Auto,
        }
    }

    pub fn is_auto(self) -> bool {
        matches!(self, CoreChoice::Auto)
    }
}

/// Outbound policy-group kind (v2rayN-style proxy groups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PolicyGroupKind {
    #[default]
    Selector,
    #[serde(alias = "urltest", alias = "url_test", alias = "url-test")]
    UrlTest,
    Fallback,
    #[serde(alias = "loadbalance", alias = "load_balance", alias = "load-balance")]
    LoadBalance,
}

impl PolicyGroupKind {
    pub fn label(self) -> &'static str {
        match self {
            PolicyGroupKind::Selector => "Selector",
            PolicyGroupKind::UrlTest => "URL test",
            PolicyGroupKind::Fallback => "Fallback",
            PolicyGroupKind::LoadBalance => "Load balance",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            PolicyGroupKind::Selector => "selector",
            PolicyGroupKind::UrlTest => "url-test",
            PolicyGroupKind::Fallback => "fallback",
            PolicyGroupKind::LoadBalance => "load-balance",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "url-test" | "urltest" | "url_test" => PolicyGroupKind::UrlTest,
            "fallback" => PolicyGroupKind::Fallback,
            "load-balance" | "loadbalance" | "load_balance" | "balance" => {
                PolicyGroupKind::LoadBalance
            }
            _ => PolicyGroupKind::Selector,
        }
    }
}

/// A named policy group (selector / url-test / fallback / load-balance).
///
/// `members` may reference profiles by id or remarks, or other policy groups by
/// id or name. Config generation resolves references to stable outbound tags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PolicyGroup {
    pub id: String,
    pub name: String,
    pub kind: PolicyGroupKind,
    pub members: Vec<String>,
    pub test_url: Option<String>,
    /// URL-test interval in seconds (0 uses the builder default).
    pub interval_secs: u32,
    /// URL-test tolerance in milliseconds (0 uses the builder default).
    pub tolerance_ms: u32,
    pub enabled: bool,
}

impl Default for PolicyGroup {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: PolicyGroupKind::Selector,
            members: Vec::new(),
            test_url: None,
            interval_secs: 0,
            tolerance_ms: 0,
            enabled: true,
        }
    }
}

impl PolicyGroup {
    pub fn new(name: impl Into<String>, kind: PolicyGroupKind, members: Vec<String>) -> Self {
        let name = name.into();
        let mut group = Self {
            name,
            kind,
            members,
            ..Self::default()
        };
        group.assign_id();
        group
    }

    pub fn compute_id(&self) -> String {
        let seed = format!(
            "policy:{}:{}:{}",
            self.name.trim(),
            self.kind.tag(),
            self.members.join(",")
        );
        stable_id("g", &seed)
    }

    pub fn assign_id(&mut self) {
        if self.id.trim().is_empty() {
            self.id = self.compute_id();
        }
    }

    pub fn with_id(mut self) -> Self {
        self.assign_id();
        self
    }

    /// A sensible outbound tag for this group.
    pub fn outbound_tag(&self) -> String {
        if self.id.trim().is_empty() {
            self.compute_id()
        } else {
            self.id.trim().to_string()
        }
    }

    pub fn test_url_or(&self, fallback: &str) -> String {
        self.test_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .to_string()
    }

    pub fn interval_or(&self, fallback_secs: u32) -> u32 {
        if self.interval_secs > 0 {
            self.interval_secs
        } else {
            fallback_secs
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    #[default]
    None,
    Tls,
    Reality,
}

impl TlsMode {
    pub fn label(self) -> &'static str {
        match self {
            TlsMode::None => "None",
            TlsMode::Tls => "TLS",
            TlsMode::Reality => "Reality",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubKind {
    #[default]
    Remote,
    Local,
}

impl SubKind {
    pub fn label(self) -> &'static str {
        match self {
            SubKind::Remote => "Remote",
            SubKind::Local => "Local",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    /// Flip between light and dark; `System` resolves to dark first.
    pub fn toggle(self) -> Self {
        match self {
            ThemePref::Dark => ThemePref::Light,
            ThemePref::Light | ThemePref::System => ThemePref::Dark,
        }
    }

    /// Whether the resolved theme is dark given the OS preference.
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::System => system_dark,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub kind: SubKind,
    pub enabled: bool,
    pub updated_at: Option<i64>,
    pub update_interval_hours: Option<u32>,
    pub usage: Option<SubUsage>,
    pub last_error: Option<String>,
    pub sort: u32,
    /// Additional subscription URLs merged with `url` (v2rayN `MoreUrl`).
    pub extra_urls: Vec<String>,
    /// Per-subscription User-Agent override; empty uses `Settings.sub_user_agent`.
    pub user_agent: String,
    /// Remarks regex filter applied to imported profiles (empty = keep all).
    pub filter: String,
    /// Conversion target for the global conversion service (empty = off).
    pub convert_target: String,
    /// Free-form note shown with the subscription.
    pub memo: String,
    /// Extra HTTP headers as a JSON object string (sent on every fetch).
    pub headers_json: String,
    /// Per-subscription pre-resolve override; `None` inherits the global setting.
    pub pre_resolve_domains: Option<bool>,
    /// Persisted group collapse state in the connections list.
    pub collapsed: bool,
}

impl Default for Subscription {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            url: String::new(),
            kind: SubKind::Remote,
            enabled: true,
            updated_at: None,
            update_interval_hours: None,
            usage: None,
            last_error: None,
            sort: 0,
            extra_urls: Vec::new(),
            user_agent: String::new(),
            filter: String::new(),
            convert_target: String::new(),
            memo: String::new(),
            headers_json: String::new(),
            pre_resolve_domains: None,
            collapsed: false,
        }
    }
}

/// Split a comma/newline-separated subscription URL list into trimmed, non-empty URLs.
pub fn parse_subscription_url_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in text.split(|c| c == ',' || c == '\n' || c == '\r') {
        let u = part.trim();
        if !u.is_empty() && !out.iter().any(|existing| existing == u) {
            out.push(u.to_string());
        }
    }
    out
}

impl Subscription {
    pub fn remote(name: impl Into<String>, url: impl Into<String>) -> Self {
        let url = url.into();
        Self {
            id: stable_id("s", &url),
            name: name.into(),
            url,
            kind: SubKind::Remote,
            enabled: true,
            ..Self::default()
        }
    }

    pub fn local(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            id: stable_id("s", &format!("local:{name}")),
            name,
            url: String::new(),
            kind: SubKind::Local,
            enabled: true,
            ..Self::default()
        }
    }

    pub fn is_remote(&self) -> bool {
        self.kind == SubKind::Remote
    }

    /// Every fetch URL for this subscription (primary `url` plus `extra_urls`).
    /// A legacy/manual state file may also have several URLs in `url` itself.
    pub fn all_urls(&self) -> Vec<String> {
        if !self.is_remote() {
            return Vec::new();
        }
        let mut urls = parse_subscription_url_list(&self.url);
        for extra in &self.extra_urls {
            for u in parse_subscription_url_list(extra) {
                if !urls.iter().any(|existing| existing == &u) {
                    urls.push(u);
                }
            }
        }
        urls
    }

    /// Whether the subscription should currently resolve domains to IPs on import.
    pub fn effective_pre_resolve(&self, global: bool) -> bool {
        self.pre_resolve_domains.unwrap_or(global)
    }

    /// Text shown in the URL(s) editor.
    pub fn urls_text(&self) -> String {
        let mut urls = if self.is_remote() {
            self.all_urls()
        } else {
            Vec::new()
        };
        if urls.is_empty() {
            urls = parse_subscription_url_list(&self.url);
        }
        urls.join("\n")
    }

    /// Build an edit draft initialized from this subscription.
    pub fn to_edit(&self) -> SubscriptionEdit {
        SubscriptionEdit {
            name: self.name.clone(),
            urls: self.urls_text(),
            enabled: self.enabled,
            sort: Some(self.sort),
            user_agent: self.user_agent.clone(),
            filter: self.filter.clone(),
            convert_target: self.convert_target.clone(),
            memo: self.memo.clone(),
            headers_json: self.headers_json.clone(),
            pre_resolve_domains: self.pre_resolve_domains,
        }
    }
}

/// Editable per-subscription settings used by the editor dialog and backend API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubscriptionEdit {
    pub name: String,
    /// Comma/newline-separated URL list; empty for local groups.
    pub urls: String,
    pub enabled: bool,
    /// Explicit sort order; `None` keeps the current position.
    pub sort: Option<u32>,
    pub user_agent: String,
    pub filter: String,
    pub convert_target: String,
    pub memo: String,
    pub headers_json: String,
    pub pre_resolve_domains: Option<bool>,
}

impl Default for SubscriptionEdit {
    fn default() -> Self {
        Self {
            name: String::new(),
            urls: String::new(),
            enabled: true,
            sort: None,
            user_agent: String::new(),
            filter: String::new(),
            convert_target: String::new(),
            memo: String::new(),
            headers_json: String::new(),
            pre_resolve_domains: None,
        }
    }
}

/// Traffic quota parsed from `subscription-userinfo`. `expire` is unix seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubUsage {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: Option<i64>,
}

impl SubUsage {
    pub fn used(&self) -> u64 {
        self.upload.saturating_add(self.download)
    }

    pub fn remaining(&self) -> u64 {
        self.total.saturating_sub(self.used())
    }

    /// Percentage used in `0.0..=100.0`; 0 when total is unknown/zero.
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            ((self.used() as f64 / self.total as f64) * 100.0).clamp(0.0, 100.0)
        }
    }

    pub fn is_expired(&self, now: i64) -> bool {
        matches!(self.expire, Some(ts) if ts > 0 && ts <= now)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub sub_id: Option<String>,
    pub remarks: String,
    pub protocol: Protocol,
    pub address: String,
    pub port: u16,
    pub uuid: Option<String>,
    pub password: Option<String>,
    pub username: Option<String>,
    pub method: Option<String>,
    pub alter_id: u16,
    pub flow: Option<String>,
    pub encryption: Option<String>,
    /// `tcp` (normalized from `raw`), `ws`, `grpc`, `http`, `httpupgrade`,
    /// `xhttp`, `kcp`, `quic`, ...
    pub network: String,
    pub header_type: Option<String>,
    pub host: Option<String>,
    pub path: Option<String>,
    pub service_name: Option<String>,
    pub mode: Option<String>,
    pub tls: TlsMode,
    pub sni: Option<String>,
    pub alpn: Vec<String>,
    pub fingerprint: Option<String>,
    pub allow_insecure: bool,
    pub public_key: Option<String>,
    pub short_id: Option<String>,
    pub spider_x: Option<String>,
    pub mldsa65_verify: Option<String>,
    pub ech_config_list: Option<String>,
    /// XHTTP `extra` JSON object, stored verbatim as a JSON string.
    pub xhttp_extra: Option<String>,
    pub plugin: Option<String>,
    pub plugin_opts: Option<String>,
    pub ssr_protocol: Option<String>,
    pub ssr_protocol_param: Option<String>,
    pub ssr_obfs: Option<String>,
    pub ssr_obfs_param: Option<String>,
    pub obfs: Option<String>,
    pub obfs_password: Option<String>,
    pub ports: Option<String>,
    pub up_mbps: Option<u32>,
    pub down_mbps: Option<u32>,
    pub congestion_control: Option<String>,
    pub udp_relay_mode: Option<String>,
    pub private_key: Option<String>,
    pub peer_public_key: Option<String>,
    pub preshared_key: Option<String>,
    pub local_address: Vec<String>,
    pub reserved: Vec<u8>,
    pub mtu: Option<u32>,
    /// Full raw core config (Xray or sing-box JSON) for `Protocol::Custom`.
    #[serde(default, alias = "custom_config", alias = "full_config")]
    pub raw_config: Option<String>,
    /// Optional per-profile core override (Auto follows settings/protocol map).
    #[serde(default, alias = "core")]
    pub core_choice: Option<CoreChoice>,
    /// Proxy chain: dial through this profile (id or remarks).
    #[serde(default, alias = "dialer_proxy", alias = "prev_proxy")]
    pub detour: Option<String>,
    /// v2rayN-style previous-proxy remark/id alias.
    #[serde(default, alias = "previous")]
    pub previous_proxy: Option<String>,
    /// v2rayN-style next-proxy remark/id.
    #[serde(default)]
    pub next_proxy: Option<String>,
    /// Optional explicit region label (otherwise detected from remarks).
    #[serde(default)]
    pub region: Option<String>,
    /// WireGuard interface DNS servers (v2rayN `WgDns` / `dns=` link param).
    #[serde(default)]
    pub dns: Vec<String>,
    /// Per-profile User-Agent override for raw/ws/gRPC/XHTTP transports.
    #[serde(default)]
    pub user_agent: Option<String>,
    /// Optional per-profile transport tuning overrides.
    #[serde(default)]
    pub transport: Option<TransportOverrides>,
    pub raw_link: Option<String>,
    pub added_at: i64,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            sub_id: None,
            remarks: String::new(),
            protocol: Protocol::default(),
            address: String::new(),
            port: 0,
            uuid: None,
            password: None,
            username: None,
            method: None,
            alter_id: 0,
            flow: None,
            encryption: None,
            network: "tcp".to_string(),
            header_type: None,
            host: None,
            path: None,
            service_name: None,
            mode: None,
            tls: TlsMode::None,
            sni: None,
            alpn: Vec::new(),
            fingerprint: None,
            allow_insecure: false,
            public_key: None,
            short_id: None,
            spider_x: None,
            mldsa65_verify: None,
            ech_config_list: None,
            xhttp_extra: None,
            plugin: None,
            plugin_opts: None,
            ssr_protocol: None,
            ssr_protocol_param: None,
            ssr_obfs: None,
            ssr_obfs_param: None,
            obfs: None,
            obfs_password: None,
            ports: None,
            up_mbps: None,
            down_mbps: None,
            congestion_control: None,
            udp_relay_mode: None,
            private_key: None,
            peer_public_key: None,
            preshared_key: None,
            local_address: Vec::new(),
            reserved: Vec::new(),
            mtu: None,
            raw_config: None,
            core_choice: None,
            detour: None,
            previous_proxy: None,
            next_proxy: None,
            region: None,
            dns: Vec::new(),
            user_agent: None,
            transport: None,
            raw_link: None,
            added_at: 0,
        }
    }
}

fn opt_str(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("")
}

fn trim_nonempty(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn canonical_network(network: &str) -> String {
    match network.trim().to_ascii_lowercase().as_str() {
        "" | "raw" => "tcp".to_string(),
        "h2" => "http".to_string(),
        other => other.to_string(),
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

impl Profile {
    /// Canonical identity of the *node*, excluding remarks, subscription,
    /// timestamps and raw link text. Two imports of the same server compare
    /// equal here.
    pub fn dedupe_key(&self) -> String {
        let alpn = self
            .alpn
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(",");
        let local = self
            .local_address
            .iter()
            .map(|s| s.trim().to_string())
            .collect::<Vec<_>>()
            .join(",");
        let mut fields: Vec<String> = vec![
            "v1".to_string(),
            self.protocol.tag().to_string(),
            self.address.trim().to_ascii_lowercase(),
            self.port.to_string(),
            opt_str(&self.uuid).to_string(),
            opt_str(&self.password).to_string(),
            opt_str(&self.username).to_string(),
            opt_str(&self.method).to_string(),
            self.alter_id.to_string(),
            opt_str(&self.flow).to_string(),
            opt_str(&self.encryption).to_string(),
            canonical_network(&self.network),
            opt_str(&self.header_type).to_string(),
            opt_str(&self.host).to_string(),
            opt_str(&self.path).to_string(),
            opt_str(&self.service_name).to_string(),
            opt_str(&self.mode).to_string(),
            self.tls.label().to_string(),
            opt_str(&self.sni).to_string(),
            alpn,
            opt_str(&self.fingerprint).to_string(),
            self.allow_insecure.to_string(),
            opt_str(&self.public_key).to_string(),
            opt_str(&self.short_id).to_string(),
            opt_str(&self.spider_x).to_string(),
            opt_str(&self.mldsa65_verify).to_string(),
            opt_str(&self.ech_config_list).to_string(),
            opt_str(&self.xhttp_extra).to_string(),
            opt_str(&self.plugin).to_string(),
            opt_str(&self.plugin_opts).to_string(),
            opt_str(&self.ssr_protocol).to_string(),
            opt_str(&self.ssr_protocol_param).to_string(),
            opt_str(&self.ssr_obfs).to_string(),
            opt_str(&self.ssr_obfs_param).to_string(),
            opt_str(&self.obfs).to_string(),
            opt_str(&self.obfs_password).to_string(),
            opt_str(&self.ports).to_string(),
            self.up_mbps.map(|v| v.to_string()).unwrap_or_default(),
            self.down_mbps.map(|v| v.to_string()).unwrap_or_default(),
            opt_str(&self.congestion_control).to_string(),
            opt_str(&self.udp_relay_mode).to_string(),
            opt_str(&self.private_key).to_string(),
            opt_str(&self.peer_public_key).to_string(),
            opt_str(&self.preshared_key).to_string(),
            local,
            hex_bytes(&self.reserved),
            self.mtu.map(|v| v.to_string()).unwrap_or_default(),
            opt_str(&self.raw_config).to_string(),
            self.core_choice.map(|c| c.tag().to_string()).unwrap_or_default(),
            opt_str(&self.detour).to_string(),
            opt_str(&self.previous_proxy).to_string(),
            opt_str(&self.next_proxy).to_string(),
        ];
        // Append optional tuning fields only when set so existing profile ids
        // and dedupe keys stay stable for state files written by older builds.
        if !self.dns.is_empty() {
            fields.push(format!("dns={}", self.dns.join(",")));
        }
        if let Some(ua) = trim_nonempty(&self.user_agent) {
            fields.push(format!("ua={ua}"));
        }
        if let Some(transport) = &self.transport {
            if let Ok(json) = serde_json::to_string(transport) {
                fields.push(format!("transport={json}"));
            }
        }
        fields.join("\u{1f}")
    }

    /// Deterministic id derived from [`Profile::dedupe_key`].
    pub fn compute_id(&self) -> String {
        stable_id("p", &self.dedupe_key())
    }

    /// Recompute the id from the profile's connection fields.
    pub fn assign_id(&mut self) {
        self.id = self.compute_id();
    }

    pub fn with_id(mut self) -> Self {
        self.assign_id();
        self
    }

    /// `host:port`, bracketing IPv6 literals.
    pub fn endpoint(&self) -> String {
        let addr = self.address.trim();
        if addr.contains(':') && !addr.starts_with('[') && !addr.ends_with(']') {
            format!("[{addr}]:{}", self.port)
        } else {
            format!("{addr}:{}", self.port)
        }
    }

    /// Short chip label such as `TCP`, `WS · TLS` or `XHTTP · Reality`.
    pub fn transport_label(&self) -> String {
        let net = canonical_network(&self.network);
        let base = match net.as_str() {
            "tcp" => "TCP".to_string(),
            "ws" => "WS".to_string(),
            "grpc" => "gRPC".to_string(),
            "http" => "HTTP".to_string(),
            "httpupgrade" => "HTTPUpgrade".to_string(),
            "xhttp" => "XHTTP".to_string(),
            "kcp" => "mKCP".to_string(),
            "quic" => "QUIC".to_string(),
            "udp" => "UDP".to_string(),
            other => other.to_ascii_uppercase(),
        };
        match self.tls {
            TlsMode::None => base,
            TlsMode::Tls => format!("{base} · TLS"),
            TlsMode::Reality => format!("{base} · Reality"),
        }
    }

    pub fn security_label(&self) -> &'static str {
        self.tls.label()
    }

    pub fn protocol_label(&self) -> &'static str {
        self.protocol.label()
    }

    /// Display name, falling back to endpoint when remarks are blank.
    pub fn display_name(&self) -> &str {
        if self.remarks.trim().is_empty() {
            &self.address
        } else {
            &self.remarks
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeKind {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    pub id: u64,
    pub kind: NoticeKind,
    pub text: String,
}

/// Mux (multiplexing) tuning shared by Xray and sing-box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MuxSettings {
    pub enabled: bool,
    /// Xray `mux.concurrency` (TCP mux); 1 or more.
    pub xray_concurrency: u16,
    /// Xray `mux.xudpConcurrency` (XUDP mux; -1 disables).
    pub xray_xudp_concurrency: i32,
    /// Xray `mux.xudpProxyUDP443`: reject / skip / allow.
    pub xray_xudp_proxy_udp443: String,
    /// sing-box `multiplex.protocol`: h2mux / smux / yamux.
    pub singbox_protocol: String,
    /// sing-box `multiplex.max_connections`.
    pub singbox_max_connections: u32,
    /// sing-box `multiplex.padding`.
    pub singbox_padding: bool,
}

impl Default for MuxSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            xray_concurrency: 8,
            xray_xudp_concurrency: 8,
            xray_xudp_proxy_udp443: "reject".to_string(),
            singbox_protocol: "smux".to_string(),
            singbox_max_connections: 4,
            singbox_padding: false,
        }
    }
}

/// TLS fragmentation tuning (Xray `finalmask` fragment; sing-box TLS fragment).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FragmentSettings {
    pub enabled: bool,
    /// `tlshello` or a packet range such as `1-3`.
    pub packets: String,
    /// Comma-separated fragment length ranges such as `50-100` or `50-100,100-200`.
    pub lengths: String,
    /// Comma-separated delays in milliseconds such as `10-20`.
    pub delays: String,
    /// Maximum number of fragments (`0` means unlimited), e.g. `5` or `5-10`.
    pub max_split: String,
    /// Also fragment the final/freedom leg (v2rayN `EnableFinalFragment`).
    pub final_split: bool,
}

impl Default for FragmentSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            packets: "tlshello".to_string(),
            lengths: "50-100".to_string(),
            delays: "10-20".to_string(),
            max_split: "0".to_string(),
            final_split: false,
        }
    }
}

/// mKCP transport tuning (Xray `kcpSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KcpSettings {
    pub mtu: u32,
    pub tti: u32,
    pub uplink_capacity: u32,
    pub downlink_capacity: u32,
    pub cwnd_multiplier: u32,
    pub max_sending_window: u32,
}

impl Default for KcpSettings {
    fn default() -> Self {
        Self {
            mtu: 1350,
            tti: 50,
            uplink_capacity: 12,
            downlink_capacity: 100,
            cwnd_multiplier: 1,
            max_sending_window: 2_097_152,
        }
    }
}

/// gRPC transport tuning (Xray `grpcSettings`; sing-box gRPC timeout fields).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrpcSettings {
    pub idle_timeout: u32,
    pub health_check_timeout: u32,
    pub permit_without_stream: bool,
    pub initial_windows_size: u32,
}

impl Default for GrpcSettings {
    fn default() -> Self {
        Self {
            idle_timeout: 60,
            health_check_timeout: 20,
            permit_without_stream: false,
            initial_windows_size: 0,
        }
    }
}

/// Happy Eyeballs / dual-stack dialing tuning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HappyEyeballsSettings {
    pub enabled: bool,
    pub try_delay_ms: u32,
    pub prioritize_ipv6: bool,
    pub interleave: u32,
    pub max_concurrent_try: u32,
}

impl Default for HappyEyeballsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            try_delay_ms: 250,
            prioritize_ipv6: false,
            interleave: 1,
            max_concurrent_try: 4,
        }
    }
}

/// Hysteria2 bandwidth and port-hopping defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HysteriaSettings {
    pub up_mbps: u32,
    pub down_mbps: u32,
    /// Port-hopping interval in seconds (minimum 5).
    pub hop_interval_secs: u32,
}

impl Default for HysteriaSettings {
    fn default() -> Self {
        Self {
            up_mbps: 100,
            down_mbps: 100,
            hop_interval_secs: 30,
        }
    }
}

/// Traffic sniffing configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SniffingSettings {
    pub enabled: bool,
    /// Destination override sniffers: http, tls, quic, fakedns.
    pub dest_override: Vec<String>,
    pub route_only: bool,
}

impl Default for SniffingSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            dest_override: vec!["http".to_string(), "tls".to_string()],
            route_only: false,
        }
    }
}

/// DNS configuration (v2rayN-style simple DNS plus raw per-core DNS objects).
///
/// Disabled by default so existing generated configs keep their previous behaviour.
/// Happy Eyeballs is intentionally not duplicated here: the DNS panel toggles the
/// shared [`Settings::happy_eyeballs`] setting from section 3.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsSettings {
    /// Enable custom DNS generation. When false, no DNS section is emitted (except
    /// the existing IPv6-off local resolver).
    pub enabled: bool,
    /// Include the system hosts file in generated DNS hosts.
    pub use_system_hosts: bool,
    /// Add common well-known host mappings (DNS providers, localhost).
    pub add_common_hosts: bool,
    /// Custom hosts table: one `domain ip [ip…]` entry per line.
    pub hosts: String,
    /// Direct / domestic DNS servers (comma or newline separated).
    pub direct_dns: String,
    /// Remote / proxy DNS servers (comma or newline separated).
    pub remote_dns: String,
    /// Bootstrap DNS servers used to resolve DNS server hostnames.
    pub bootstrap_dns: String,
    /// Expected IPs/CIDRs or `geoip:<region>` used to validate direct regional domains.
    pub direct_expected_ips: String,
    /// Enable FakeIP responses.
    pub fakeip_enabled: bool,
    /// Apply FakeIP globally (true) or only to proxy DNS rules (false).
    pub fakeip_global: bool,
    /// IPv4 FakeIP pool range.
    pub fakeip_ipv4_range: String,
    /// Enable an IPv6 FakeIP pool (ignored when AAAA queries are blocked).
    pub fakeip_ipv6_enabled: bool,
    /// IPv6 FakeIP pool range.
    pub fakeip_ipv6_range: String,
    /// Domain suffix patterns excluded from FakeIP (one per line/comma).
    pub fakeip_filter: String,
    /// Block AAAA (IPv6 address) queries.
    pub block_aaaa: bool,
    /// Block DNS service-binding queries.
    pub block_binding_query: bool,
    /// Block SVCB/HTTPS queries (ECH / HTTP3 discovery).
    pub block_svcb_https: bool,
    /// Serve stale DNS answers (Xray).
    pub serve_stale: bool,
    /// Query upstream DNS servers in parallel (Xray).
    pub parallel_query: bool,
    /// Direct / freedom outbound resolution strategy (`Strategy4Freedom`).
    pub strategy_freedom: String,
    /// Proxy outbound target resolution strategy (`Strategy4Proxy`).
    pub strategy_proxy: String,
    /// Proxy dial resolution strategy (`Strategy4ProxyDial`).
    pub strategy_proxy_dial: String,
    /// Raw/custom Xray `dns` JSON object; non-empty overrides the basic Xray DNS.
    pub xray_dns_json: String,
    /// Raw/custom sing-box `dns` JSON object; non-empty overrides the basic sing-box DNS.
    pub singbox_dns_json: String,
}

impl Default for DnsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            use_system_hosts: false,
            add_common_hosts: false,
            hosts: String::new(),
            direct_dns: "223.5.5.5".to_string(),
            remote_dns: "1.1.1.1".to_string(),
            bootstrap_dns: "8.8.8.8".to_string(),
            direct_expected_ips: String::new(),
            fakeip_enabled: false,
            fakeip_global: true,
            fakeip_ipv4_range: "198.18.0.0/15".to_string(),
            fakeip_ipv6_enabled: false,
            fakeip_ipv6_range: "fc00::/18".to_string(),
            fakeip_filter: String::new(),
            block_aaaa: false,
            block_binding_query: false,
            block_svcb_https: false,
            serve_stale: false,
            parallel_query: false,
            strategy_freedom: "AsIs".to_string(),
            strategy_proxy: "AsIs".to_string(),
            strategy_proxy_dial: "AsIs".to_string(),
            xray_dns_json: String::new(),
            singbox_dns_json: String::new(),
        }
    }
}

/// Which traffic a routing rule applies to (v2rayN-style rule type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleType {
    #[default]
    Routing,
    #[serde(alias = "DNS")]
    Dns,
    All,
}

impl RuleType {
    pub fn label(self) -> &'static str {
        match self {
            RuleType::Routing => "Routing",
            RuleType::Dns => "DNS",
            RuleType::All => "All",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            RuleType::Routing => "routing",
            RuleType::Dns => "dns",
            RuleType::All => "all",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "dns" => RuleType::Dns,
            "all" | "both" => RuleType::All,
            _ => RuleType::Routing,
        }
    }
}

/// Regional built-in routing presets. `Default` is the baseline private/LAN
/// bypass profile; the others add region-specific direct rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoutingPreset {
    #[default]
    Default,
    China,
    Iran,
    Russia,
}

impl RoutingPreset {
    pub const ALL: [RoutingPreset; 4] = [
        RoutingPreset::Default,
        RoutingPreset::China,
        RoutingPreset::Iran,
        RoutingPreset::Russia,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RoutingPreset::Default => "Default",
            RoutingPreset::China => "China",
            RoutingPreset::Iran => "Iran",
            RoutingPreset::Russia => "Russia",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            RoutingPreset::Default => "default",
            RoutingPreset::China => "china",
            RoutingPreset::Iran => "iran",
            RoutingPreset::Russia => "russia",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "china" | "cn" => RoutingPreset::China,
            "iran" | "ir" => RoutingPreset::Iran,
            "russia" | "ru" => RoutingPreset::Russia,
            _ => RoutingPreset::Default,
        }
    }
}

/// One routing rule (v2rayN-style AND conditions with a single target).
///
/// Every condition list is OR within its own field and AND across fields.
/// Domain lists distinguish full / suffix / keyword / regex / geosite, IP
/// lists distinguish CIDR / geoip / `ext:` files, ports accept single numbers
/// and `a-b` ranges, and the target may be `proxy`, `direct`, `block`, a
/// profile id/remark or a policy group id/name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingRule {
    pub id: String,
    pub enabled: bool,
    pub remark: String,
    pub rule_type: RuleType,
    /// Full domain matches (`full:example.com` in Xray).
    pub domain_full: Vec<String>,
    /// Domain suffix matches (`domain:example.com` in Xray).
    pub domain_suffix: Vec<String>,
    /// Keyword domain matches (`keyword:ads` in Xray).
    pub domain_keyword: Vec<String>,
    /// Regular-expression domain matches (`regexp:` in Xray).
    pub domain_regex: Vec<String>,
    /// Geosite names (with or without a `geosite:` prefix).
    pub geosite: Vec<String>,
    /// IP addresses / CIDR prefixes.
    pub ip_cidr: Vec<String>,
    /// GeoIP country codes / names (with or without `geoip:`).
    pub geoip: Vec<String>,
    /// Xray `ext:` entries (`ext:path:tag` or just `path:tag`).
    pub ip_ext: Vec<String>,
    /// Destination ports (`80`, `443`, `1000-2000`).
    pub ports: Vec<String>,
    /// Source ports (`1000-2000`).
    pub source_ports: Vec<String>,
    /// `""` (any), `tcp`, `udp` or `tcp,udp`.
    pub network: String,
    /// Sniffed / payload protocols (`http`, `tls`, `quic`, `bittorrent`…).
    pub protocol: Vec<String>,
    /// Inbound tags (`socks`, `socks2`, `socks3`, `tun`).
    pub inbound_tags: Vec<String>,
    /// Process names (sing-box; ignored by Xray).
    pub process_name: Vec<String>,
    /// Source IP addresses / CIDR prefixes.
    pub source_ip: Vec<String>,
    /// Outbound target: `proxy`, `direct`, `block`, profile remark/id or policy group.
    pub outbound: String,
}

impl Default for RoutingRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            remark: String::new(),
            rule_type: RuleType::Routing,
            domain_full: Vec::new(),
            domain_suffix: Vec::new(),
            domain_keyword: Vec::new(),
            domain_regex: Vec::new(),
            geosite: Vec::new(),
            ip_cidr: Vec::new(),
            geoip: Vec::new(),
            ip_ext: Vec::new(),
            ports: Vec::new(),
            source_ports: Vec::new(),
            network: String::new(),
            protocol: Vec::new(),
            inbound_tags: Vec::new(),
            process_name: Vec::new(),
            source_ip: Vec::new(),
            outbound: "proxy".to_string(),
        }
    }
}

impl RoutingRule {
    pub fn new(remark: impl Into<String>, outbound: impl Into<String>) -> Self {
        let mut rule = Self {
            remark: remark.into(),
            outbound: {
                let o = outbound.into();
                if o.trim().is_empty() {
                    "proxy".to_string()
                } else {
                    o
                }
            },
            ..Self::default()
        };
        rule.assign_id();
        rule
    }

    pub fn compute_id(&self) -> String {
        let mut probe = self.clone();
        probe.id.clear();
        let json = serde_json::to_string(&probe).unwrap_or_default();
        stable_id("r", &json)
    }

    pub fn assign_id(&mut self) {
        if self.id.trim().is_empty() {
            self.id = self.compute_id();
        }
    }

    pub fn with_id(mut self) -> Self {
        self.id.clear();
        self.assign_id();
        self
    }

    /// Human-readable one-line summary for lists and confirmation captions.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.domain_full.is_empty() {
            parts.push(format!("full {}", self.domain_full.join(",")));
        }
        if !self.domain_suffix.is_empty() {
            parts.push(format!("suffix {}", self.domain_suffix.join(",")));
        }
        if !self.domain_keyword.is_empty() {
            parts.push(format!("keyword {}", self.domain_keyword.join(",")));
        }
        if !self.domain_regex.is_empty() {
            parts.push(format!("regex {}", self.domain_regex.join(",")));
        }
        if !self.geosite.is_empty() {
            parts.push(format!("geosite {}", self.geosite.join(",")));
        }
        if !self.ip_cidr.is_empty() {
            parts.push(format!("ip {}", self.ip_cidr.join(",")));
        }
        if !self.geoip.is_empty() {
            parts.push(format!("geoip {}", self.geoip.join(",")));
        }
        if !self.ip_ext.is_empty() {
            parts.push(format!("ext {}", self.ip_ext.join(",")));
        }
        if !self.ports.is_empty() {
            parts.push(format!("port {}", self.ports.join(",")));
        }
        if !self.source_ports.is_empty() {
            parts.push(format!("srcPort {}", self.source_ports.join(",")));
        }
        if !self.network.trim().is_empty() {
            parts.push(format!("net {}", self.network.trim()));
        }
        if !self.protocol.is_empty() {
            parts.push(format!("proto {}", self.protocol.join(",")));
        }
        if !self.inbound_tags.is_empty() {
            parts.push(format!("in {}", self.inbound_tags.join(",")));
        }
        if !self.process_name.is_empty() {
            parts.push(format!("proc {}", self.process_name.join(",")));
        }
        if !self.source_ip.is_empty() {
            parts.push(format!("src {}", self.source_ip.join(",")));
        }
        let cond = if parts.is_empty() {
            "any".to_string()
        } else {
            parts.join(" · ")
        };
        let target = if self.outbound.trim().is_empty() {
            "proxy"
        } else {
            self.outbound.trim()
        };
        format!("{cond} → {target}")
    }

    /// Whether the rule has at least one condition besides the target.
    pub fn has_conditions(&self) -> bool {
        !self.domain_full.is_empty()
            || !self.domain_suffix.is_empty()
            || !self.domain_keyword.is_empty()
            || !self.domain_regex.is_empty()
            || !self.geosite.is_empty()
            || !self.ip_cidr.is_empty()
            || !self.geoip.is_empty()
            || !self.ip_ext.is_empty()
            || !self.ports.is_empty()
            || !self.source_ports.is_empty()
            || !self.network.trim().is_empty()
            || !self.protocol.is_empty()
            || !self.inbound_tags.is_empty()
            || !self.process_name.is_empty()
            || !self.source_ip.is_empty()
    }
}

/// Persisted routing configuration: rule list, final outbound, per-core
/// domain strategies, geo source URLs and extra inbound ports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingSettings {
    pub rules: Vec<RoutingRule>,
    /// Final/default outbound tag (`proxy`, `direct`, `block`, profile or group).
    pub default_outbound: String,
    /// Xray routing `domainStrategy`: AsIs / IPIfNonMatch / IPOnDemand.
    pub routing_domain_strategy_xray: String,
    /// sing-box resolver strategy: prefer_ipv4 / prefer_ipv6 / ipv4_only / ipv6_only.
    pub routing_domain_strategy_singbox: String,
    /// Xray freedom outbound `domainStrategy`: AsIs / UseIP / UseIPv4 / UseIPv6.
    pub freedom_domain_strategy_xray: String,
    /// sing-box outbound resolution strategy (empty = follow routing strategy).
    pub freedom_domain_strategy_singbox: String,
    /// Base URL for Xray geoip.dat / geosite.dat downloads.
    pub geo_source_url: String,
    /// Base URL for sing-box `.srs` rule-set downloads.
    pub srs_source_url: String,
    /// Route rules template source URL (downloaded into the config dir).
    pub route_rules_template_source_url: String,
    /// Geo/rule-set auto-update interval in hours (0 = off).
    pub geo_update_interval_hours: u32,
    /// Unix timestamp of the last successful geo download.
    pub last_geo_update: Option<i64>,
    /// Last applied regional preset (`default`, `china`, `iran`, `russia`).
    pub preset: String,
    /// Custom local sing-box rule-set file or directory (`LvCustomRulesetPath4Singbox`).
    pub custom_ruleset_path_singbox: String,
    /// Custom Xray routing rules JSON file.
    pub custom_ruleset_path_xray: String,
    /// Optional second local mixed port (`socks2` inbound; 0 = off).
    pub second_port: u16,
    /// Optional LAN mixed port listening on 0.0.0.0 (`socks3` inbound; 0 = off).
    pub lan_port: u16,
}

impl Default for RoutingSettings {
    fn default() -> Self {
        Self {
            rules: Vec::new(),
            default_outbound: "proxy".to_string(),
            routing_domain_strategy_xray: "AsIs".to_string(),
            routing_domain_strategy_singbox: "prefer_ipv4".to_string(),
            freedom_domain_strategy_xray: "AsIs".to_string(),
            freedom_domain_strategy_singbox: String::new(),
            geo_source_url: "https://github.com/v2fly/geoip/releases/latest/download/".to_string(),
            srs_source_url: "https://github.com/SagerNet/sing-geosite/raw/rule-set/".to_string(),
            route_rules_template_source_url: String::new(),
            geo_update_interval_hours: 0,
            last_geo_update: None,
            preset: "default".to_string(),
            custom_ruleset_path_singbox: String::new(),
            custom_ruleset_path_xray: String::new(),
            second_port: 0,
            lan_port: 0,
        }
    }
}

impl RoutingSettings {
    /// Whether any custom routing rule (enabled or disabled) is configured.
    pub fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }
}

/// Optional per-profile tuning overrides. Any `Some` value replaces the
/// corresponding global setting for that profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportOverrides {
    pub mux: Option<MuxSettings>,
    pub fragment: Option<FragmentSettings>,
    pub kcp: Option<KcpSettings>,
    pub grpc: Option<GrpcSettings>,
    pub happy_eyeballs: Option<HappyEyeballsSettings>,
}


/// TUN mode settings (sing-box `tun` inbound and Xray route-only/legacy front-end).
///
/// Disabled by default so existing generated configs are unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunSettings {
    pub enabled: bool,
    /// Integration style: `singbox` (native sing-box `tun` inbound) or
    /// `xray_route_only` (companion sing-box TUN front-end routing into the local
    /// mixed/Xray inbound; legacy protect-style route-only mode).
    pub integration: String,
    /// Interface stack: `gvisor`, `system` or `mixed`.
    pub stack: String,
    /// TUN MTU (v2rayN default 9000).
    pub mtu: u32,
    /// TUN interface name.
    pub interface_name: String,
    /// Configure routes automatically.
    pub auto_route: bool,
    /// Strict route (prevent leaks outside the TUN).
    pub strict_route: bool,
    /// Enable Linux nftables auto-redirect (sing-box `auto_redirect`).
    pub auto_redirect: bool,
    /// IPv4 TUN address in CIDR; empty disables IPv4.
    pub ipv4_address: String,
    /// IPv6 TUN address in CIDR; empty disables IPv6.
    pub ipv6_address: String,
    /// ICMP routing policy: `auto` / `direct` / `proxy` / `block`.
    pub icmp_policy: String,
    /// Point the system DNS at the TUN gateway while TUN is active.
    pub auto_system_dns: bool,
    /// TUN DNS handling: `hijack` (sing-box hijack-dns rule), `gateway`
    /// (system DNS points at the TUN gateway) or `off`.
    pub dns_mode: String,
    /// Extra CIDR routes through the TUN (comma/newline separated).
    pub route_addresses: String,
    /// CIDR ranges excluded from the TUN routes (comma/newline separated).
    pub route_exclude_addresses: String,
    /// Optional sing-box `platform.http_proxy` bridging (server port = mixed port).
    pub platform_http_proxy: bool,
}

impl Default for TunSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            integration: "singbox".to_string(),
            stack: "mixed".to_string(),
            mtu: 9000,
            interface_name: "bifrost0".to_string(),
            auto_route: true,
            strict_route: true,
            auto_redirect: false,
            ipv4_address: "172.19.0.1/30".to_string(),
            ipv6_address: "fdfe:dcba:9876::1/126".to_string(),
            icmp_policy: "auto".to_string(),
            auto_system_dns: true,
            dns_mode: "hijack".to_string(),
            route_addresses: String::new(),
            route_exclude_addresses: String::new(),
            platform_http_proxy: false,
        }
    }
}

impl TunSettings {
    pub fn native_singbox(&self) -> bool {
        self.enabled && !self.route_only_frontend()
    }

    pub fn route_only_frontend(&self) -> bool {
        self.enabled && matches!(self.integration.as_str(),"xray_route_only" | "linux_helper")
    }
}

/// System proxy behaviour beyond the legacy `Settings.system_proxy` master toggle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemProxySettings {
    /// Mode when system proxy automation is active: `set` / `clear` / `leave`
    /// (`leave` or `unchanged` never touches the system proxy).
    pub mode: String,
    /// Proxy type: `manual` or `pac`.
    pub proxy_type: String,
    /// PAC URL or custom PAC file path (used when `proxy_type` is `pac`).
    pub pac_url: String,
    /// Optional user script run instead of built-in backends (`set`/`clear` args).
    pub custom_script_path: String,
    /// Bypass/exception list (comma/newline/semicolon separated).
    pub exceptions: String,
    /// Do not proxy local/private hostnames and addresses.
    pub not_proxy_local: bool,
    /// Advanced protocol: `http` / `socks` / `auto` (`http` uses HTTP+HTTPS,
    /// `socks` uses SOCKS, `auto` configures every supported protocol).
    pub protocol: String,
    /// Backend override: `auto` / `gnome` / `kde` / `macos` / `windows` / `none`.
    pub backend: String,
}

impl Default for SystemProxySettings {
    fn default() -> Self {
        Self {
            mode: "set".to_string(),
            proxy_type: "manual".to_string(),
            pac_url: String::new(),
            custom_script_path: String::new(),
            exceptions: String::new(),
            not_proxy_local: true,
            protocol: "auto".to_string(),
            backend: "auto".to_string(),
        }
    }
}

/// Tray / window / startup behaviour. Fields are persisted even where the
/// platform or Rune backend cannot act on them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraySettings {
    /// Show the system tray icon while Bifrost runs.
    pub enabled: bool,
    /// Hide the main window to the tray instead of quitting on close.
    pub hide_on_close: bool,
    /// Start hidden in the tray.
    pub auto_hide_on_startup: bool,
    /// macOS: show the app in the Dock (false = menu-bar accessory app).
    pub show_in_dock: bool,
    /// Keep a single running instance (default on for compatibility).
    pub single_instance: bool,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hide_on_close: false,
            auto_hide_on_startup: false,
            show_in_dock: true,
            single_instance: true,
        }
    }
}

/// Persisted per-profile traffic counters. `day` is `unix_seconds / 86400`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileStats {
    pub up: u64,
    pub down: u64,
    pub today_up: u64,
    pub today_down: u64,
    pub day: i64,
}

impl ProfileStats {
    /// Roll the daily counters when the UTC day changed.
    pub fn roll_day(&mut self, day: i64) {
        if self.day != day {
            self.day = day;
            self.today_up = 0;
            self.today_down = 0;
        }
    }

    pub fn add(&mut self, up: u64, down: u64, day: i64) {
        self.roll_day(day);
        self.up = self.up.saturating_add(up);
        self.down = self.down.saturating_add(down);
        self.today_up = self.today_up.saturating_add(up);
        self.today_down = self.today_down.saturating_add(down);
    }

    /// Today's counters as seen on `day` (zero after a day change before another sample).
    pub fn today_on(&self, day: i64) -> (u64, u64) {
        if self.day == day {
            (self.today_up, self.today_down)
        } else {
            (0, 0)
        }
    }
}

/// Geoposition / exit-IP information returned by the IP API lookup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IpInfo {
    pub ip: String,
    pub country: String,
    pub asn: String,
}

impl IpInfo {
    pub fn summary(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if !self.country.trim().is_empty() {
            parts.push(self.country.trim());
        }
        if !self.asn.trim().is_empty() {
            parts.push(self.asn.trim());
        }
        if !self.ip.trim().is_empty() {
            parts.push(self.ip.trim());
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListOrientation {
    #[default]
    Vertical,
    Horizontal,
}

impl ListOrientation {
    pub fn label(self) -> &'static str {
        match self {
            ListOrientation::Vertical => "Vertical list",
            ListOrientation::Horizontal => "Horizontal grid",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RowHeight {
    Compact,
    #[default]
    Standard,
    Comfortable,
}

impl RowHeight {
    pub fn label(self) -> &'static str {
        match self {
            RowHeight::Compact => "Compact",
            RowHeight::Standard => "Standard",
            RowHeight::Comfortable => "Comfortable",
        }
    }

    pub fn points(self) -> f32 {
        match self {
            RowHeight::Compact => 40.0,
            RowHeight::Standard => 54.0,
            RowHeight::Comfortable => 68.0,
        }
    }
}

/// Persisted connection-list view configuration (v2rayN-style columns and layout).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewSettings {
    pub show_protocol: bool,
    pub show_remarks: bool,
    pub show_address: bool,
    pub show_port: bool,
    pub show_network: bool,
    pub show_security: bool,
    pub show_subscription: bool,
    pub show_delay: bool,
    pub show_speed: bool,
    pub show_ip: bool,
    pub show_today: bool,
    pub show_total: bool,
    /// Hide the IP-info column without clearing the column preference.
    pub hide_ip_column: bool,
    /// Leading columns rendered with fixed widths before flexible columns.
    pub frozen_columns: u8,
    /// Size compact columns from their content instead of fixed minima.
    pub auto_fit_columns: bool,
    pub orientation: ListOrientation,
    pub row_height: RowHeight,
    /// Toggle for in-app drag-and-drop row reordering.
    pub drag_sort: bool,
    /// Double-clicking a connection row activates (connects/disconnects) it.
    #[serde(default = "default_true")]
    pub double_click_activate: bool,
    /// Last observed window size (logical points), restored on next launch.
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            show_protocol: true,
            show_remarks: true,
            show_address: true,
            show_port: false,
            show_network: false,
            show_security: false,
            show_subscription: false,
            show_delay: true,
            show_speed: false,
            show_ip: false,
            show_today: false,
            show_total: false,
            hide_ip_column: false,
            frozen_columns: 1,
            auto_fit_columns: false,
            orientation: ListOrientation::Vertical,
            row_height: RowHeight::Standard,
            drag_sort: false,
            double_click_activate: true,
            window_width: None,
            window_height: None,
        }
    }
}

impl ViewSettings {
    pub fn ip_visible(&self) -> bool {
        self.show_ip && !self.hide_ip_column
    }
}

/// WebDAV remote backup settings (v2rayN `WebDavItem`: URL, username, password, directory).
///
/// Password is only sent as HTTP Basic auth to the configured WebDAV URL and is never
/// written to logs or notices. All fields default empty so older state files load unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDavSettings {
    pub url: String,
    pub username: String,
    pub password: String,
    pub directory: String,
}

impl Default for WebDavSettings {
    fn default() -> Self {
        Self {
            url: String::new(),
            username: String::new(),
            password: String::new(),
            directory: "bifrost_backup".to_string(),
        }
    }
}

impl WebDavSettings {
    pub fn is_configured(&self) -> bool {
        !self.url.trim().is_empty()
    }
}

/// Core logging preferences (v2rayN LogLevel / EnableLog).
///
/// `level` is stored using the canonical names `debug`, `info`, `warn`, `error` and `none`
/// (`warning` is accepted as an alias when loading). The config generators map these onto
/// sing-box and Xray level names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogSettings {
    pub level: String,
    /// Write core stdout/stderr to `logs/core.log` (default preserves historic behaviour).
    pub to_file: bool,
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            level: "warn".to_string(),
            to_file: true,
        }
    }
}

/// Appearance, typography and language preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// Safe accent preset id: `default`, `ember`, `teal`, `violet`, `green`, `amber`, `rose`.
    pub accent: String,
    /// Bundled/system font family: `Inter`, `IBM Plex Mono` or `System`.
    pub font_family: String,
    /// Font size scale in percent (clamped 85–140).
    pub font_scale_percent: u16,
    /// UI language: `en` or `zh-CN` (key chrome strings; English fallback).
    pub language: String,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            accent: "default".to_string(),
            font_family: "Inter".to_string(),
            font_scale_percent: 100,
            language: "en".to_string(),
        }
    }
}

/// In-app and optional OS-global keyboard shortcut preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeySettings {
    /// Enable in-app shortcuts handled by the main window.
    pub in_app_enabled: bool,
    /// Register OS-global shortcuts where the desktop supports them (off by default).
    pub global_enabled: bool,
    /// Per-action accelerator overrides keyed by action id; empty/absent uses the default.
    pub bindings: std::collections::BTreeMap<String, String>,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            in_app_enabled: true,
            global_enabled: false,
            bindings: std::collections::BTreeMap::new(),
        }
    }
}

/// Update-check feeds and channel preferences. All URLs are GitHub release API endpoints
/// (or a compatible `{version, tag_name, assets, ...}` JSON object); empty disables the check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    pub app_update_url: String,
    pub sing_box_update_url: String,
    pub xray_update_url: String,
    /// Include pre-releases (switches GitHub `releases/latest` to the releases list).
    pub include_prerelease: bool,
    /// Send update checks/downloads through the running local mixed proxy when connected.
    pub use_proxy: bool,
    pub auto_check: bool,
}

pub const DEFAULT_APP_UPDATE_URL: &str =
    "https://api.github.com/repos/roninlp/bifrost/releases/latest";
pub const DEFAULT_SING_BOX_UPDATE_URL: &str =
    "https://api.github.com/repos/SagerNet/sing-box/releases/latest";
pub const DEFAULT_XRAY_UPDATE_URL: &str =
    "https://api.github.com/repos/XTLS/Xray-core/releases/latest";

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            app_update_url: DEFAULT_APP_UPDATE_URL.to_string(),
            sing_box_update_url: DEFAULT_SING_BOX_UPDATE_URL.to_string(),
            xray_update_url: DEFAULT_XRAY_UPDATE_URL.to_string(),
            include_prerelease: false,
            use_proxy: false,
            auto_check: false,
        }
    }
}

/// Live Clash-style view preferences (sing-box pool Clash API only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClashSettings {
    /// UI auto-refresh interval for active connections, in milliseconds.
    pub connections_interval_ms: u32,
    /// UI auto-refresh interval for proxy groups, in milliseconds.
    pub proxies_interval_ms: u32,
    /// Connections table sort key: `host`, `rule`, `traffic`, `chains` or `age`.
    pub sort: String,
    /// Optional JSON object deep-merged into generated sing-box configs after templates.
    pub mixin_json: Option<String>,
}

impl Default for ClashSettings {
    fn default() -> Self {
        Self {
            connections_interval_ms: 1000,
            proxies_interval_ms: 3000,
            sort: "host".to_string(),
            mixin_json: None,
        }
    }
}

/// Safe accent preset ids for the appearance picker.
pub const ACCENT_PRESETS: &[(&str, &str)] = &[
    ("default", "Default"),
    ("ember", "Ember"),
    ("teal", "Teal"),
    ("violet", "Violet"),
    ("green", "Green"),
    ("amber", "Amber"),
    ("rose", "Rose"),
];

/// Supported UI language ids.
pub const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("zh-CN", "简体中文")];

/// Supported font family choices.
pub const FONT_FAMILIES: &[&str] = &["Inter", "IBM Plex Mono", "System"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mixed_port: u16,
    pub api_port: u16,
    pub sing_box_path: String,
    pub xray_path: String,
    pub test_url: String,
    pub test_timeout_ms: u32,
    /// Download speed-test URL (`SpeedTestUrl`).
    pub speed_test_url: String,
    /// Speed-test per-request timeout in milliseconds (`SpeedTestTimeout`).
    pub speed_test_timeout_ms: u32,
    /// Maximum response bytes downloaded for a speed test, in KiB.
    pub speed_test_page_size_kb: u32,
    /// Optional fast "real ping" URL (`SpeedPingTestUrl`); empty falls back to `test_url`.
    pub speed_ping_test_url: String,
    /// UDP delay test target (`UdpTestTarget`), e.g. `ntp:pool.ntp.org` or `host:port`.
    pub udp_test_target: String,
    /// Concurrent workers for mixed multi-tests (speed/UDP, v2rayN `MixedConcurrencyCount`).
    pub mixed_concurrency_count: u32,
    /// Concurrent workers for real-delay batches.
    pub real_test_concurrency: u32,
    /// Concurrent workers for TCP latency batches.
    pub tcp_test_concurrency: u32,
    /// Last selected quick test preset (`fast` / `balanced` / `thorough` / `custom`).
    pub test_preset: String,
    /// Run a TCP latency test automatically after a subscription update.
    pub auto_test_after_update: bool,
    /// Remove profiles whose test failed after a test batch completes.
    pub auto_remove_invalid: bool,
    /// Sort connections by latency result after a test batch completes.
    pub auto_sort_after_test: bool,
    /// Clear failed entries from result maps after a test batch completes.
    pub remove_invalid_from_results: bool,
    pub sub_user_agent: String,
    /// Global subscription conversion service URL template (v2rayN `SubConvertUrl`, e.g.
    /// `https://sub.example/sub?url={0}`); empty disables conversion.
    #[serde(default)]
    pub sub_convert_url: String,
    /// Fetch subscription updates through the running local mixed proxy.
    #[serde(default)]
    pub sub_update_use_proxy: bool,
    /// Subscription/group ids selected for the update workflow (empty = all enabled).
    #[serde(default)]
    pub sub_update_selected_groups: Vec<String>,
    pub auto_update_hours: u32,
    pub theme: ThemePref,
    pub system_proxy: bool,
    pub bypass_lan: bool,
    /// Per-protocol core mapping keyed by [`Protocol::tag`] (`vmess`, `vless`, ...).
    #[serde(default)]
    pub core_map: BTreeMap<String, CoreChoice>,
    /// Optional full sing-box JSON template merged into generated sing-box configs.
    #[serde(default)]
    pub sing_box_template: Option<String>,
    /// Optional full Xray JSON template merged into generated Xray configs.
    #[serde(default)]
    pub xray_template: Option<String>,
    /// Multiplexing tuning for Xray and sing-box.
    #[serde(default)]
    pub mux: MuxSettings,
    /// TLS fragmentation tuning.
    #[serde(default)]
    pub fragment: FragmentSettings,
    /// mKCP tuning (Xray).
    #[serde(default)]
    pub kcp: KcpSettings,
    /// gRPC tuning.
    #[serde(default)]
    pub grpc: GrpcSettings,
    /// Happy Eyeballs / dual-stack tuning.
    #[serde(default)]
    pub happy_eyeballs: HappyEyeballsSettings,
    /// Hysteria2 default bandwidth and port-hopping interval.
    #[serde(default)]
    pub hysteria: HysteriaSettings,
    /// Traffic sniffing configuration.
    #[serde(default)]
    pub sniffing: SniffingSettings,
    /// Default TLS fingerprint (uTLS) when a profile does not set one.
    #[serde(default)]
    pub default_fingerprint: String,
    /// Default User-Agent for raw HTTP header, WS, gRPC and XHTTP transports.
    #[serde(default)]
    pub default_user_agent: String,
    /// Outbound IPv4 source address (Xray `sendThrough`, sing-box `inet4_bind_address`).
    #[serde(default)]
    pub send_through: String,
    /// Outbound interface name (Xray `sockopt.interface`, sing-box `bind_interface`).
    #[serde(default)]
    pub bind_interface: String,
    /// Resolve server domains to IPs when importing new profiles (keeps SNI/Host).
    #[serde(default)]
    pub pre_resolve_domains: bool,
    /// Enable sing-box `experimental.cache_file`.
    #[serde(default)]
    pub cache_file_enabled: bool,
    /// Allow IPv6 resolution/connections (disable to prefer IPv4 only).
    #[serde(default)]
    pub ipv6_enabled: bool,
    /// Routing rules, final outbound, domain strategies, geo sources and inbound ports.
    #[serde(default)]
    pub routing: RoutingSettings,
    /// DNS settings (basic + advanced raw objects).
    #[serde(default)]
    pub dns: DnsSettings,
    /// TUN mode settings.
    #[serde(default)]
    pub tun: TunSettings,
    /// Detailed system proxy settings (PAC, exceptions, backends).
    #[serde(default)]
    pub system_proxy_settings: SystemProxySettings,
    /// Tray / window / startup preferences.
    #[serde(default)]
    pub tray: TraySettings,
    /// Start Bifrost automatically at login.
    #[serde(default)]
    pub start_on_boot: bool,
    /// Connection list columns / layout preferences.
    #[serde(default)]
    pub view: ViewSettings,
    /// Keep older entries when deduplicating (default preserves historic behaviour).
    #[serde(default = "default_true")]
    pub keep_older_on_dedupe: bool,
    /// Enable per-profile traffic statistics accumulation.
    #[serde(default)]
    pub stats_enabled: bool,
    /// HTTP(S) endpoint returning IP/country/ASN JSON for explicit lookups.
    #[serde(default = "default_ip_api_url")]
    pub ip_api_url: String,
    /// WebDAV remote backup/restore settings.
    #[serde(default)]
    pub webdav: WebDavSettings,
    /// Core log level and file logging toggle.
    #[serde(default)]
    pub log: LogSettings,
    /// Appearance, typography and language preferences.
    #[serde(default)]
    pub ui: UiSettings,
    /// Keyboard shortcut preferences.
    #[serde(default)]
    pub hotkeys: HotkeySettings,
    /// App / core update check feeds.
    #[serde(default)]
    pub updates: UpdateSettings,
    /// Live Clash-style view preferences and sing-box mixin override.
    #[serde(default)]
    pub clash: ClashSettings,
}

fn default_true() -> bool {
    true
}

fn default_ip_api_url() -> String {
    "https://ipinfo.io/json".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mixed_port: 20808,
            api_port: 20809,
            sing_box_path: String::new(),
            xray_path: String::new(),
            test_url: "https://www.gstatic.com/generate_204".to_string(),
            test_timeout_ms: 5000,
            speed_test_url: "https://speed.cloudflare.com/__down?bytes=10485760".to_string(),
            speed_test_timeout_ms: 10000,
            speed_test_page_size_kb: 1024,
            speed_ping_test_url: String::new(),
            udp_test_target: "ntp:pool.ntp.org".to_string(),
            mixed_concurrency_count: 10,
            real_test_concurrency: 10,
            tcp_test_concurrency: 32,
            test_preset: "balanced".to_string(),
            auto_test_after_update: false,
            auto_remove_invalid: false,
            auto_sort_after_test: false,
            remove_invalid_from_results: false,
            sub_user_agent: "v2rayN/7.25.6".to_string(),
            sub_convert_url: String::new(),
            sub_update_use_proxy: false,
            sub_update_selected_groups: Vec::new(),
            auto_update_hours: 0,
            theme: ThemePref::System,
            system_proxy: false,
            bypass_lan: true,
            core_map: BTreeMap::new(),
            sing_box_template: None,
            xray_template: None,
            mux: MuxSettings::default(),
            fragment: FragmentSettings::default(),
            kcp: KcpSettings::default(),
            grpc: GrpcSettings::default(),
            happy_eyeballs: HappyEyeballsSettings::default(),
            hysteria: HysteriaSettings::default(),
            sniffing: SniffingSettings::default(),
            default_fingerprint: "chrome".to_string(),
            default_user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".to_string(),
            send_through: String::new(),
            bind_interface: String::new(),
            pre_resolve_domains: false,
            cache_file_enabled: true,
            ipv6_enabled: true,
            routing: RoutingSettings::default(),
            dns: DnsSettings::default(),
            tun: TunSettings::default(),
            system_proxy_settings: SystemProxySettings::default(),
            tray: TraySettings::default(),
            start_on_boot: false,
            view: ViewSettings::default(),
            keep_older_on_dedupe: true,
            stats_enabled: false,
            ip_api_url: default_ip_api_url(),
            webdav: WebDavSettings::default(),
            log: LogSettings::default(),
            ui: UiSettings::default(),
            hotkeys: HotkeySettings::default(),
            updates: UpdateSettings::default(),
            clash: ClashSettings::default(),
        }
    }
}

impl Settings {
    /// URL used by real-delay / fast-ping tests: `SpeedPingTestUrl` when set,
    /// otherwise the regular `test_url`.
    pub fn effective_real_test_url(&self) -> &str {
        let ping = self.speed_ping_test_url.trim();
        if ping.is_empty() {
            self.test_url.trim()
        } else {
            ping
        }
    }

    /// Core preference for a protocol tag (Auto when unset).
    pub fn core_for(&self, protocol_tag: &str) -> CoreChoice {
        self.core_map
            .get(&protocol_tag.trim().to_ascii_lowercase())
            .copied()
            .unwrap_or(CoreChoice::Auto)
    }

    pub fn set_core_for(&mut self, protocol_tag: &str, choice: CoreChoice) {
        let key = protocol_tag.trim().to_ascii_lowercase();
        if choice.is_auto() {
            self.core_map.remove(&key);
        } else {
            self.core_map.insert(key, choice);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    pub version: u32,
    pub subscriptions: Vec<Subscription>,
    pub profiles: Vec<Profile>,
    pub settings: Settings,
    pub active_id: Option<String>,
    pub selected_id: Option<String>,
    pub policy_groups: Vec<PolicyGroup>,
    /// Per-profile traffic counters keyed by profile id.
    #[serde(default)]
    pub stats: BTreeMap<String, ProfileStats>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            version: 1,
            subscriptions: Vec::new(),
            profiles: Vec::new(),
            settings: Settings::default(),
            active_id: None,
            selected_id: None,
            policy_groups: Vec::new(),
            stats: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a64_known_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x85944171f73967e8);
        assert_eq!(stable_id("p", "x").len(), 17);
        assert!(stable_id("s", "https://example.com/sub").starts_with('s'));
    }

    #[test]
    fn protocol_labels_tags_roundtrip() {
        let all = [
            Protocol::Vmess,
            Protocol::Vless,
            Protocol::Trojan,
            Protocol::Shadowsocks,
            Protocol::ShadowsocksR,
            Protocol::Hysteria,
            Protocol::Hysteria2,
            Protocol::Tuic,
            Protocol::WireGuard,
            Protocol::AnyTls,
            Protocol::Socks,
            Protocol::Http,
            Protocol::Naive,
            Protocol::Masque,
            Protocol::Custom,
        ];
        for p in all {
            assert_eq!(Protocol::from_tag(p.tag()), p, "tag {}", p.tag());
            assert!(!p.label().is_empty());
        }
        assert_eq!(Protocol::from_tag("Shadowsocks"), Protocol::Shadowsocks);
        assert_eq!(Protocol::from_tag("hy2"), Protocol::Hysteria2);
        assert_eq!(Protocol::from_tag("wireguard"), Protocol::WireGuard);
        assert_eq!(Protocol::from_tag("nonsense"), Protocol::Custom);
        assert_eq!(Protocol::from_tag("any_tls"), Protocol::AnyTls);
        assert_eq!(Protocol::from_tag("masque"), Protocol::Masque);
        assert_eq!(CoreChoice::from_tag("sing-box"), CoreChoice::SingBox);
        assert_eq!(CoreChoice::from_tag("xray"), CoreChoice::Xray);
        assert_eq!(CoreChoice::from_tag("auto"), CoreChoice::Auto);
        assert_eq!(PolicyGroupKind::from_tag("url-test"), PolicyGroupKind::UrlTest);
        assert_eq!(
            PolicyGroupKind::from_tag("load-balance"),
            PolicyGroupKind::LoadBalance
        );
        assert_eq!(PolicyGroupKind::from_tag("fallback"), PolicyGroupKind::Fallback);
    }

    #[test]
    fn policy_group_and_new_fields_serde_defaults() {
        let group = PolicyGroup::new(
            "Asia",
            PolicyGroupKind::UrlTest,
            vec!["p1".into(), "p2".into()],
        );
        assert!(group.id.starts_with('g'));
        assert_eq!(group.outbound_tag(), group.id);
        assert!(group.enabled);
        let json = serde_json::to_string(&group).unwrap();
        let back: PolicyGroup = serde_json::from_str(&json).unwrap();
        assert_eq!(back, group);
        let minimal: PolicyGroup =
            serde_json::from_str(r#"{"name":"Fallback","kind":"fallback"}"#).unwrap();
        assert_eq!(minimal.kind, PolicyGroupKind::Fallback);
        assert!(minimal.enabled);
        assert_eq!(minimal.interval_secs, 0);

        let settings: Settings =
            serde_json::from_str(r#"{"core_map":{"vless":"xray"}}"#).unwrap();
        assert_eq!(settings.core_for("vless"), CoreChoice::Xray);
        assert_eq!(settings.core_for("vmess"), CoreChoice::Auto);
        assert!(settings.sing_box_template.is_none());

        let profile: Profile = serde_json::from_str(
            r#"{"protocol":"custom","raw_config":"{}","previous_proxy":"p-a"}"#,
        )
        .unwrap();
        assert_eq!(profile.protocol, Protocol::Custom);
        assert_eq!(profile.raw_config.as_deref(), Some("{}"));
        assert_eq!(profile.previous_proxy.as_deref(), Some("p-a"));

        let state: PersistedState = serde_json::from_str("{}").unwrap();
        assert!(state.policy_groups.is_empty());
        let state: PersistedState = serde_json::from_str(
            r#"{"policy_groups":[{"name":"G","kind":"load-balance","members":["p1"]}]}"#,
        )
        .unwrap();
        assert_eq!(state.policy_groups[0].kind, PolicyGroupKind::LoadBalance);
    }

    #[test]
    fn tun_system_proxy_tray_defaults_and_serde_compat() {
        let s = Settings::default();
        assert!(!s.tun.enabled);
        assert!(!s.start_on_boot);
        assert_eq!(s.tun.stack, "mixed");
        assert_eq!(s.tun.mtu, 9000);
        assert_eq!(s.tun.integration, "singbox");
        assert_eq!(s.system_proxy_settings.mode, "set");
        assert_eq!(s.system_proxy_settings.proxy_type, "manual");
        assert!(s.system_proxy_settings.not_proxy_local);
        assert!(!s.tray.enabled);
        assert!(!s.tray.hide_on_close);
        assert!(s.tray.single_instance);
        assert!(s.tray.show_in_dock);

        // Older state JSON without the new objects still loads with defaults off.
        let old: Settings = serde_json::from_str(
            r#"{"mixed_port":20808,"system_proxy":true,"bypass_lan":false}"#,
        )
        .unwrap();
        assert!(old.system_proxy);
        assert!(!old.tun.enabled);
        assert_eq!(old.system_proxy_settings.mode, "set");
        assert!(!old.start_on_boot);
        assert!(!old.tray.enabled);

        // New fields round-trip.
        let mut custom = Settings::default();
        custom.tun.enabled = true;
        custom.tun.stack = "gvisor".into();
        custom.tun.mtu = 1400;
        custom.tun.route_exclude_addresses = "10.0.0.0/8".into();
        custom.system_proxy_settings.proxy_type = "pac".into();
        custom.system_proxy_settings.pac_url = "https://pac.example.test/p.pac".into();
        custom.system_proxy_settings.exceptions = "*.example.test".into();
        custom.tray.enabled = true;
        custom.tray.hide_on_close = true;
        custom.start_on_boot = true;
        let json = serde_json::to_string(&custom).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, custom);
    }

    #[test]
    fn theme_toggle_and_resolve() {
        assert_eq!(ThemePref::Light.toggle(), ThemePref::Dark);
        assert_eq!(ThemePref::Dark.toggle(), ThemePref::Light);
        assert_eq!(ThemePref::System.toggle(), ThemePref::Dark);
        assert!(ThemePref::System.is_dark(true));
        assert!(!ThemePref::System.is_dark(false));
        assert!(ThemePref::Dark.is_dark(false));
        assert!(!ThemePref::Light.is_dark(true));
    }

    #[test]
    fn usage_math() {
        let u = SubUsage {
            upload: 100,
            download: 250,
            total: 1000,
            expire: Some(100),
        };
        assert_eq!(u.used(), 350);
        assert_eq!(u.remaining(), 650);
        assert!((u.percent() - 35.0).abs() < 1e-9);
        assert!(!u.is_expired(99));
        assert!(u.is_expired(100));

        let over = SubUsage {
            upload: 900,
            download: 900,
            total: 1000,
            expire: None,
        };
        assert_eq!(over.remaining(), 0);
        assert!((over.percent() - 100.0).abs() < 1e-9);

        let unlimited = SubUsage {
            upload: 5,
            download: 5,
            total: 0,
            expire: None,
        };
        assert_eq!(unlimited.percent(), 0.0);
        assert_eq!(unlimited.remaining(), 0);
    }

    #[test]
    fn profile_helpers_and_stable_id() {
        let p = Profile {
            protocol: Protocol::Vless,
            address: "example.com".into(),
            port: 443,
            uuid: Some("11111111-2222-3333-4444-555555555555".into()),
            network: "ws".into(),
            tls: TlsMode::Tls,
            remarks: "Node A".into(),
            sub_id: Some("s1".into()),
            added_at: 1234,
            raw_link: Some("vless://...".into()),
            ..Profile::default()
        };
        assert_eq!(p.endpoint(), "example.com:443");
        assert_eq!(p.transport_label(), "WS · TLS");
        assert_eq!(p.security_label(), "TLS");
        assert_eq!(p.protocol_label(), "VLESS");
        assert_eq!(p.id, String::new());
        let id = p.compute_id();
        assert_eq!(id.len(), 17);
        assert!(id.starts_with('p'));

        // remarks / subscription / timestamps / raw link don't affect identity.
        let mut q = p.clone();
        q.remarks = "Other".into();
        q.sub_id = None;
        q.added_at = 0;
        q.raw_link = None;
        assert_eq!(q.dedupe_key(), p.dedupe_key());
        assert_eq!(q.compute_id(), id);

        // connection fields do.
        let mut r = p.clone();
        r.port = 8443;
        assert_ne!(r.dedupe_key(), p.dedupe_key());
        let mut s = p.clone();
        s.tls = TlsMode::Reality;
        assert_ne!(s.dedupe_key(), p.dedupe_key());

        let v6 = Profile {
            address: "2001:db8::1".into(),
            port: 443,
            ..Profile::default()
        };
        assert_eq!(v6.endpoint(), "[2001:db8::1]:443");
        let raw = Profile {
            network: "raw".into(),
            ..Profile::default()
        };
        assert_eq!(raw.transport_label(), "TCP");
        let xhttp = Profile {
            network: "xhttp".into(),
            tls: TlsMode::Reality,
            ..Profile::default()
        };
        assert_eq!(xhttp.transport_label(), "XHTTP · Reality");
        let with_id = p.clone().with_id();
        assert_eq!(with_id.id, id);
    }

    #[test]
    fn defaults_match_contract() {
        let s = Settings::default();
        assert_eq!(s.mixed_port, 20808);
        assert_eq!(s.api_port, 20809);
        assert_eq!(s.test_url, "https://www.gstatic.com/generate_204");
        assert_eq!(s.test_timeout_ms, 5000);
        assert_eq!(s.sub_user_agent, "v2rayN/7.25.6");
        assert_eq!(s.auto_update_hours, 0);
        assert_eq!(s.theme, ThemePref::System);
        assert!(!s.system_proxy);
        assert!(s.bypass_lan);
        assert!(s.core_map.is_empty());
        assert!(s.sing_box_template.is_none());
        assert!(s.xray_template.is_none());
        assert!(!s.mux.enabled);
        assert_eq!(s.mux.xray_concurrency, 8);
        assert_eq!(s.mux.xray_xudp_concurrency, 8);
        assert_eq!(s.mux.xray_xudp_proxy_udp443, "reject");
        assert_eq!(s.mux.singbox_protocol, "smux");
        assert_eq!(s.mux.singbox_max_connections, 4);
        assert!(!s.mux.singbox_padding);
        assert!(!s.fragment.enabled);
        assert_eq!(s.fragment.packets, "tlshello");
        assert_eq!(s.fragment.lengths, "50-100");
        assert_eq!(s.fragment.delays, "10-20");
        assert_eq!(s.fragment.max_split, "0");
        assert!(!s.fragment.final_split);
        assert_eq!(s.kcp.mtu, 1350);
        assert_eq!(s.kcp.tti, 50);
        assert_eq!(s.kcp.uplink_capacity, 12);
        assert_eq!(s.kcp.downlink_capacity, 100);
        assert_eq!(s.kcp.cwnd_multiplier, 1);
        assert_eq!(s.kcp.max_sending_window, 2_097_152);
        assert_eq!(s.grpc.idle_timeout, 60);
        assert_eq!(s.grpc.health_check_timeout, 20);
        assert!(!s.grpc.permit_without_stream);
        assert_eq!(s.grpc.initial_windows_size, 0);
        assert!(!s.happy_eyeballs.enabled);
        assert_eq!(s.happy_eyeballs.try_delay_ms, 250);
        assert!(!s.happy_eyeballs.prioritize_ipv6);
        assert_eq!(s.happy_eyeballs.interleave, 1);
        assert_eq!(s.happy_eyeballs.max_concurrent_try, 4);
        assert_eq!(s.hysteria.up_mbps, 100);
        assert_eq!(s.hysteria.down_mbps, 100);
        assert_eq!(s.hysteria.hop_interval_secs, 30);
        assert!(s.sniffing.enabled);
        assert_eq!(s.sniffing.dest_override, vec!["http", "tls"]);
        assert!(!s.sniffing.route_only);
        assert!(s.webdav.url.is_empty());
        assert_eq!(s.webdav.directory, "bifrost_backup");
        assert_eq!(s.default_fingerprint, "chrome");
        assert!(!s.default_user_agent.trim().is_empty());
        assert!(s.send_through.is_empty());
        assert!(s.bind_interface.is_empty());
        assert!(!s.pre_resolve_domains);
        assert!(s.cache_file_enabled);
        assert!(s.ipv6_enabled);
        assert!(s.routing.rules.is_empty());
        assert_eq!(s.routing.default_outbound, "proxy");
        assert_eq!(s.routing.routing_domain_strategy_xray, "AsIs");
        assert_eq!(s.routing.routing_domain_strategy_singbox, "prefer_ipv4");
        assert_eq!(s.routing.second_port, 0);
        assert_eq!(s.routing.lan_port, 0);
        assert!(!s.dns.enabled);
        assert_eq!(s.dns.direct_dns, "223.5.5.5");
        assert_eq!(s.dns.remote_dns, "1.1.1.1");
        assert_eq!(s.dns.bootstrap_dns, "8.8.8.8");
        assert_eq!(s.dns.fakeip_ipv4_range, "198.18.0.0/15");
        assert_eq!(s.dns.fakeip_ipv6_range, "fc00::/18");
        assert!(!s.dns.fakeip_enabled);
        assert!(s.dns.fakeip_global);
        assert!(!s.dns.fakeip_ipv6_enabled);
        assert_eq!(s.dns.strategy_freedom, "AsIs");
        assert_eq!(s.dns.strategy_proxy, "AsIs");
        assert_eq!(s.dns.strategy_proxy_dial, "AsIs");
        let st = PersistedState::default();
        assert_eq!(st.version, 1);
        assert!(st.subscriptions.is_empty());
        assert!(st.profiles.is_empty());
        assert!(st.active_id.is_none());
    }

    #[test]
    fn testing_settings_defaults_and_real_url_fallback() {
        let s = Settings::default();
        assert_eq!(s.speed_test_timeout_ms, 10_000);
        assert_eq!(s.speed_test_page_size_kb, 1024);
        assert_eq!(s.mixed_concurrency_count, 10);
        assert_eq!(s.real_test_concurrency, 10);
        assert_eq!(s.tcp_test_concurrency, 32);
        assert_eq!(s.test_preset, "balanced");
        assert_eq!(s.udp_test_target, "ntp:pool.ntp.org");
        assert!(s.speed_ping_test_url.is_empty());
        assert_eq!(s.effective_real_test_url(), s.test_url);
        assert!(!s.auto_test_after_update);
        assert!(!s.auto_remove_invalid);
        assert!(!s.auto_sort_after_test);
        assert!(!s.remove_invalid_from_results);

        let mut custom = s.clone();
        custom.speed_ping_test_url = "https://ping.example/204".into();
        assert_eq!(custom.effective_real_test_url(), "https://ping.example/204");
        let json = serde_json::to_string(&custom).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, custom);

        let old: Settings = serde_json::from_str(r#"{"mixed_port":20808}"#).unwrap();
        assert_eq!(old.speed_test_page_size_kb, 1024);
        assert_eq!(old.webdav, WebDavSettings::default());
        assert_eq!(old.mixed_concurrency_count, 10);
        assert_eq!(old.udp_test_target, "ntp:pool.ntp.org");
    }

    #[test]
    fn serde_is_forward_compatible() {
        // Missing fields fall back to defaults.
        let sub: Subscription = serde_json::from_str(r#"{"id":"s1"}"#).unwrap();
        assert_eq!(sub.id, "s1");
        assert!(sub.enabled);
        assert_eq!(sub.kind, SubKind::Remote);

        let profile: Profile =
            serde_json::from_str(r#"{"address":"a.example","port":443}"#).unwrap();
        assert_eq!(profile.network, "tcp");
        assert_eq!(profile.tls, TlsMode::None);
        assert!(profile.dns.is_empty());
        assert!(profile.user_agent.is_none());
        assert!(profile.transport.is_none());

        let settings: Settings = serde_json::from_str(r#"{"mixed_port":1234}"#).unwrap();
        assert_eq!(settings.mixed_port, 1234);
        assert_eq!(settings.api_port, 20809);
        assert_eq!(settings.mux, MuxSettings::default());
        assert_eq!(settings.fragment, FragmentSettings::default());
        assert_eq!(settings.kcp, KcpSettings::default());
        assert_eq!(settings.grpc, GrpcSettings::default());
        assert_eq!(settings.happy_eyeballs, HappyEyeballsSettings::default());
        assert_eq!(settings.hysteria, HysteriaSettings::default());
        assert_eq!(settings.sniffing, SniffingSettings::default());
        // Partial nested objects fill their missing fields from defaults.
        let partial: Settings = serde_json::from_str(
            r#"{"mux":{"enabled":true},"fragment":{"lengths":"60-120"},"sniffing":{"route_only":true}}"#,
        )
        .unwrap();
        assert!(partial.mux.enabled);
        assert_eq!(partial.mux.xray_concurrency, 8);
        assert!(!partial.fragment.enabled);
        assert_eq!(partial.fragment.lengths, "60-120");
        assert_eq!(partial.fragment.packets, "tlshello");
        assert!(partial.sniffing.enabled);
        assert!(partial.sniffing.route_only);
        assert_eq!(partial.sniffing.dest_override, vec!["http", "tls"]);
        assert_eq!(partial.routing, RoutingSettings::default());
        assert_eq!(settings.dns, DnsSettings::default());
        let partial_dns: Settings = serde_json::from_str(
            r#"{"dns":{"enabled":true,"block_aaaa":true,"hosts":"a.example 1.2.3.4","strategies":"ignored"}}"#,
        )
        .unwrap();
        assert!(partial_dns.dns.enabled);
        assert!(partial_dns.dns.block_aaaa);
        assert_eq!(partial_dns.dns.hosts, "a.example 1.2.3.4");
        assert_eq!(partial_dns.dns.fakeip_ipv4_range, "198.18.0.0/15");
        assert_eq!(partial_dns.dns.fakeip_ipv6_range, "fc00::/18");
        assert!(partial_dns.dns.fakeip_global);

        // Routing rules are forward/backward compatible and defaults fill missing fields.
        let partial_rule: RoutingRule = serde_json::from_str(
            r#"{"remark":"Ads","domain_suffix":["example.invalid"],"outbound":"direct"}"#,
        )
        .unwrap();
        assert!(partial_rule.enabled);
        assert_eq!(partial_rule.rule_type, RuleType::Routing);
        assert_eq!(partial_rule.domain_suffix, vec!["example.invalid"]);
        let partial_routing: RoutingSettings = serde_json::from_str(
            r#"{"default_outbound":"direct","rules":[{"id":"r1","geoip":["cn"],"outbound":"direct"}]}"#,
        )
        .unwrap();
        assert_eq!(partial_routing.default_outbound, "direct");
        assert_eq!(partial_routing.rules.len(), 1);
        assert_eq!(partial_routing.rules[0].geoip, vec!["cn"]);
        assert_eq!(
            partial_routing.routing_domain_strategy_singbox,
            "prefer_ipv4"
        );

        let state: PersistedState = serde_json::from_str("{}").unwrap();
        assert_eq!(state.version, 1);
        assert_eq!(state.settings, Settings::default());

        // Unknown fields are ignored.
        let state: PersistedState =
            serde_json::from_str(r#"{"version":1,"future_field":{"a":1}}"#).unwrap();
        assert_eq!(state.version, 1);
    }

    #[test]
    fn all_model_types_json_roundtrip() {
        let state = PersistedState {
            version: 1,
            subscriptions: vec![Subscription::remote("Sub", "https://example.com/s")],
            profiles: vec![Profile {
                id: "p1".into(),
                remarks: "Node".into(),
                protocol: Protocol::Trojan,
                address: "example.net".into(),
                port: 443,
                password: Some("secret".into()),
                tls: TlsMode::Tls,
                alpn: vec!["h2".into(), "http/1.1".into()],
                ..Profile::default()
            }],
            settings: Settings {
                routing: RoutingSettings {
                    rules: vec![RoutingRule {
                        domain_suffix: vec!["example.invalid".into()],
                        outbound: "direct".into(),
                        ..RoutingRule::new("Example", "direct")
                    }],
                    default_outbound: "direct".into(),
                    ..RoutingSettings::default()
                },
                ..Settings::default()
            },
            active_id: Some("p1".into()),
            selected_id: None,
            policy_groups: vec![PolicyGroup::new(
                "Group",
                PolicyGroupKind::Selector,
                vec!["p1".into()],
            )],
            stats: BTreeMap::new(),
        };
        let json = serde_json::to_string_pretty(&state).unwrap();
        let back: PersistedState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, state);
        let notice = Notice {
            id: 7,
            kind: NoticeKind::Warning,
            text: "hi".into(),
        };
        let back: Notice = serde_json::from_str(&serde_json::to_string(&notice).unwrap()).unwrap();
        assert_eq!(back, notice);
        assert_eq!(NoticeKind::default(), NoticeKind::Info);
    }
}
