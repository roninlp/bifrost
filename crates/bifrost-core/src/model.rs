//! Persistent data model shared by the parser, config generators, store and UI.
//!
//! Every type serializes to JSON with `#[serde(default)]` so that state files
//! written by older or newer builds keep loading when fields are added or
//! removed.

use serde::{Deserialize, Serialize};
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
            "naive" => Protocol::Naive,
            _ => Protocol::Custom,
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
        }
    }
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
            raw_link: None,
            added_at: 0,
        }
    }
}

fn opt_str(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("")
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
        let fields: Vec<String> = vec![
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
        ];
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mixed_port: u16,
    pub api_port: u16,
    pub sing_box_path: String,
    pub xray_path: String,
    pub test_url: String,
    pub test_timeout_ms: u32,
    pub sub_user_agent: String,
    pub auto_update_hours: u32,
    pub theme: ThemePref,
    pub system_proxy: bool,
    pub bypass_lan: bool,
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
            sub_user_agent: "v2rayN/7.25.6".to_string(),
            auto_update_hours: 0,
            theme: ThemePref::System,
            system_proxy: false,
            bypass_lan: true,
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
        let st = PersistedState::default();
        assert_eq!(st.version, 1);
        assert!(st.subscriptions.is_empty());
        assert!(st.profiles.is_empty());
        assert!(st.active_id.is_none());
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

        let settings: Settings = serde_json::from_str(r#"{"mixed_port":1234}"#).unwrap();
        assert_eq!(settings.mixed_port, 1234);
        assert_eq!(settings.api_port, 20809);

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
            settings: Settings::default(),
            active_id: Some("p1".into()),
            selected_id: None,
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
