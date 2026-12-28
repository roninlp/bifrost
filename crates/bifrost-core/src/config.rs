//! sing-box 1.13 pool/single and Xray 26 single-profile config generation.

use crate::link::{decode_base64_bytes, normalize_cidr, normalize_network};
use crate::model::{Profile, Protocol, TlsMode};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("no sing-box compatible profiles")]
    NoProfiles,
    #[error("profile is not supported: {0}")]
    Unsupported(String),
    #[error("invalid profile: {0}")]
    InvalidProfile(String),
    #[error("invalid config value: {0}")]
    InvalidValue(String),
}

/// Options for a sing-box pool config (selector + Clash API + mixed inbound).
#[derive(Debug, Clone)]
pub struct PoolOptions<'a> {
    pub mixed_port: u16,
    pub api_port: u16,
    pub active_tag: Option<&'a str>,
    pub bypass_lan: bool,
}

impl Default for PoolOptions<'_> {
    fn default() -> Self {
        Self {
            mixed_port: 20808,
            api_port: 20809,
            active_tag: None,
            bypass_lan: true,
        }
    }
}

/// Options for a single-profile config (mixed inbound port).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SingleOptions {
    pub mixed_port: u16,
}

impl Default for SingleOptions {
    fn default() -> Self {
        Self { mixed_port: 20808 }
    }
}

fn nonempty(opt: &Option<String>) -> bool {
    opt.as_deref().map(str::trim).is_some_and(|s| !s.is_empty())
}

fn trim_opt(opt: &Option<String>) -> Option<String> {
    opt.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn normalize_wg_key_raw(s: &str) -> Result<String, String> {
    let bytes =
        decode_base64_bytes(s.trim()).ok_or_else(|| "key is not valid base64".to_string())?;
    if bytes.len() != 32 {
        return Err(format!(
            "WireGuard key must decode to 32 bytes (got {})",
            bytes.len()
        ));
    }
    Ok(STANDARD.encode(bytes))
}

fn normalize_reality_key_raw(s: &str) -> Result<String, String> {
    let bytes = decode_base64_bytes(s.trim())
        .ok_or_else(|| "public key is not valid base64".to_string())?;
    if bytes.len() != 32 {
        return Err(format!(
            "reality public key must decode to 32 bytes (got {})",
            bytes.len()
        ));
    }
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn hy2_server_ports(ports: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for part in ports.split(',') {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        if let Some((a, b)) = t.split_once('-').or_else(|| t.split_once(':')) {
            let pa: u16 = a
                .trim()
                .parse()
                .map_err(|_| format!("invalid port range start: '{a}'"))?;
            let pb: u16 = b
                .trim()
                .parse()
                .map_err(|_| format!("invalid port range end: '{b}'"))?;
            if pa == 0 || pb == 0 || pa > pb {
                return Err(format!("invalid port range: '{t}'"));
            }
            out.push(format!("{pa}:{pb}"));
        } else {
            let p: u16 = t.parse().map_err(|_| format!("invalid port: '{t}'"))?;
            if p == 0 {
                return Err("invalid port 0".to_string());
            }
            out.push(p.to_string());
        }
    }
    if out.is_empty() {
        return Err("empty server ports".to_string());
    }
    Ok(out)
}

/// Checks shared by both config generators: address/port and required
/// credentials, plus WireGuard key/reality key validity.
fn basic_check(p: &Profile) -> Result<(), String> {
    if p.address.trim().is_empty() {
        return Err("missing server address".to_string());
    }
    if p.port == 0 {
        return Err("invalid port 0".to_string());
    }
    match p.protocol {
        Protocol::Vless | Protocol::Vmess => {
            if !nonempty(&p.uuid) {
                return Err(format!("{} requires a uuid", p.protocol.label()));
            }
        }
        Protocol::Trojan | Protocol::Hysteria | Protocol::Hysteria2 | Protocol::AnyTls => {
            if !nonempty(&p.password) {
                return Err(format!("{} requires a password", p.protocol.label()));
            }
        }
        Protocol::Shadowsocks | Protocol::ShadowsocksR => {
            if !nonempty(&p.method) {
                return Err(format!("{} requires a cipher method", p.protocol.label()));
            }
            if !nonempty(&p.password) {
                return Err(format!("{} requires a password", p.protocol.label()));
            }
        }
        Protocol::Tuic => {
            if !nonempty(&p.uuid) {
                return Err("TUIC requires a uuid".to_string());
            }
            if !nonempty(&p.password) {
                return Err("TUIC requires a password".to_string());
            }
        }
        Protocol::WireGuard => {
            if !nonempty(&p.private_key) {
                return Err("WireGuard requires a private key".to_string());
            }
            if !nonempty(&p.peer_public_key) {
                return Err("WireGuard requires a peer public key".to_string());
            }
            if p.local_address.is_empty() || p.local_address.iter().all(|a| a.trim().is_empty()) {
                return Err("WireGuard requires an interface address".to_string());
            }
            normalize_wg_key_raw(p.private_key.as_deref().unwrap_or(""))?;
            normalize_wg_key_raw(p.peer_public_key.as_deref().unwrap_or(""))?;
            if let Some(psk) = trim_opt(&p.preshared_key) {
                normalize_wg_key_raw(&psk)?;
            }
        }
        Protocol::Naive => {
            if !nonempty(&p.username) {
                return Err("Naive requires a username".to_string());
            }
            if !nonempty(&p.password) {
                return Err("Naive requires a password".to_string());
            }
        }
        Protocol::Socks | Protocol::Http | Protocol::Custom => {}
    }
    if p.tls == TlsMode::Reality {
        let pk =
            trim_opt(&p.public_key).ok_or_else(|| "reality requires a public key".to_string())?;
        normalize_reality_key_raw(&pk)?;
    }
    Ok(())
}

/// Whether sing-box 1.13 can run this profile.
pub fn sing_box_supported(p: &Profile) -> Result<(), String> {
    match p.protocol {
        Protocol::ShadowsocksR => {
            return Err("ShadowsocksR is not supported by sing-box".to_string());
        }
        Protocol::Hysteria => {
            return Err("Hysteria v1 is not supported by sing-box".to_string());
        }
        Protocol::Naive => return Err("Naive proxy is not supported by sing-box".to_string()),
        Protocol::Custom => return Err("custom protocol is not supported".to_string()),
        _ => {}
    }
    basic_check(p)?;

    let network = normalize_network(&p.network);
    match p.protocol {
        Protocol::Vless => {
            if let Some(enc) = trim_opt(&p.encryption)
                && !enc.eq_ignore_ascii_case("none")
            {
                return Err("VLESS encryption requires Xray".to_string());
            }
        }
        Protocol::Shadowsocks => {
            if let Some(plugin) = trim_opt(&p.plugin) {
                let lower = plugin.to_ascii_lowercase();
                if !matches!(
                    lower.as_str(),
                    "obfs-local" | "simple-obfs" | "v2ray-plugin"
                ) {
                    return Err(format!(
                        "shadowsocks plugin '{plugin}' is not supported by sing-box"
                    ));
                }
            }
        }
        Protocol::Hysteria2 => {
            if let Some(obfs) = trim_opt(&p.obfs) {
                if !obfs.eq_ignore_ascii_case("salamander") {
                    return Err(format!(
                        "hysteria2 obfs '{obfs}' is not supported by sing-box"
                    ));
                }
                if !nonempty(&p.obfs_password) {
                    return Err("hysteria2 salamander obfs requires a password".to_string());
                }
            } else if nonempty(&p.obfs_password) {
                return Err("hysteria2 obfs password without obfs mode".to_string());
            }
            if let Some(ports) = trim_opt(&p.ports) {
                hy2_server_ports(&ports)?;
            }
        }
        _ => {}
    }

    let stream_proto = matches!(
        p.protocol,
        Protocol::Vless
            | Protocol::Vmess
            | Protocol::Trojan
            | Protocol::Shadowsocks
            | Protocol::AnyTls
            | Protocol::Socks
            | Protocol::Http
    );
    if stream_proto {
        if matches!(
            p.protocol,
            Protocol::AnyTls | Protocol::Socks | Protocol::Http | Protocol::Shadowsocks
        ) && network != "tcp"
        {
            return Err(format!(
                "transport '{network}' is not supported for {} by sing-box",
                p.protocol.label()
            ));
        }
        match network.as_str() {
            "tcp" | "ws" | "grpc" | "http" | "httpupgrade" => {}
            "xhttp" => return Err("xhttp transport requires Xray".to_string()),
            other => return Err(format!("transport '{other}' is not supported by sing-box")),
        }
        if matches!(
            p.protocol,
            Protocol::Vless | Protocol::Vmess | Protocol::Trojan
        ) && network == "tcp"
            && let Some(ht) = trim_opt(&p.header_type)
            && !ht.eq_ignore_ascii_case("none")
        {
            return Err(format!("tcp header type '{ht}' requires Xray"));
        }
    }
    Ok(())
}

/// Whether the Xray single-profile builder can handle this profile.
pub fn xray_supported(p: &Profile) -> Result<(), String> {
    match p.protocol {
        Protocol::Vless
        | Protocol::Vmess
        | Protocol::Trojan
        | Protocol::Shadowsocks
        | Protocol::Socks
        | Protocol::Http => {}
        other => {
            return Err(format!(
                "{} is not supported by the Xray single-profile builder",
                other.label()
            ));
        }
    }
    basic_check(p)?;
    let network = normalize_network(&p.network);
    if network == "http" {
        return Err("HTTP/2 transport was removed from Xray 26; use XHTTP".to_string());
    }
    match network.as_str() {
        "tcp" | "ws" | "grpc" | "xhttp" | "httpupgrade" => {}
        other => return Err(format!("transport '{other}' is not supported by Xray")),
    }
    if p.protocol == Protocol::Shadowsocks {
        if network != "tcp" {
            return Err("Shadowsocks over non-TCP transports is not supported".to_string());
        }
        if let Some(plugin) = trim_opt(&p.plugin) {
            let lower = plugin.to_ascii_lowercase();
            if !matches!(
                lower.as_str(),
                "obfs-local" | "simple-obfs" | "v2ray-plugin"
            ) {
                return Err(format!(
                    "shadowsocks plugin '{plugin}' is not supported by Xray"
                ));
            }
        }
    }
    if p.protocol == Protocol::Vless {
        // Xray validates VLESS encryption strings itself; only sanity check syntax.
        if let Some(enc) = trim_opt(&p.encryption)
            && !enc.eq_ignore_ascii_case("none")
            && !enc.starts_with("mlkem768x25519plus.")
        {
            return Err(format!("unsupported VLESS encryption: {enc}"));
        }
    }
    Ok(())
}

/// True when the profile must run on the single-profile Xray engine.
pub fn xray_required(p: &Profile) -> bool {
    xray_supported(p).is_ok() && sing_box_supported(p).is_err()
}

/// True when either engine can connect this profile.
pub fn is_connectable(p: &Profile) -> bool {
    sing_box_supported(p).is_ok() || xray_supported(p).is_ok()
}

// ---------------------------------------------------------------------------
// sing-box

fn insert_str<T: Into<String>>(map: &mut Map<String, Value>, key: &str, value: T) {
    map.insert(key.to_string(), Value::String(value.into()));
}

fn insert_opt_str(map: &mut Map<String, Value>, key: &str, value: &Option<String>) {
    if let Some(v) = trim_opt(value) {
        map.insert(key.to_string(), Value::String(v));
    }
}

fn singbox_transport(p: &Profile) -> Result<Option<Value>, ConfigError> {
    let network = normalize_network(&p.network);
    match network.as_str() {
        "tcp" => Ok(None),
        "ws" => {
            let mut m = Map::new();
            insert_str(&mut m, "type", "ws");
            m.insert(
                "path".to_string(),
                Value::String(p.path.clone().unwrap_or_else(|| "/".to_string())),
            );
            if let Some(host) = trim_opt(&p.host) {
                m.insert("headers".to_string(), json!({ "Host": host }));
            }
            Ok(Some(Value::Object(m)))
        }
        "grpc" => {
            let mut m = Map::new();
            insert_str(&mut m, "type", "grpc");
            m.insert(
                "service_name".to_string(),
                Value::String(p.service_name.clone().unwrap_or_default()),
            );
            Ok(Some(Value::Object(m)))
        }
        "httpupgrade" => {
            let mut m = Map::new();
            insert_str(&mut m, "type", "httpupgrade");
            insert_opt_str(&mut m, "host", &p.host);
            m.insert(
                "path".to_string(),
                Value::String(p.path.clone().unwrap_or_else(|| "/".to_string())),
            );
            Ok(Some(Value::Object(m)))
        }
        "http" => {
            let mut m = Map::new();
            insert_str(&mut m, "type", "http");
            insert_opt_str(&mut m, "host", &p.host);
            m.insert(
                "path".to_string(),
                Value::String(p.path.clone().unwrap_or_else(|| "/".to_string())),
            );
            Ok(Some(Value::Object(m)))
        }
        other => Err(ConfigError::Unsupported(format!(
            "transport '{other}' is not supported by sing-box"
        ))),
    }
}

fn singbox_tls_object(
    p: &Profile,
    default_alpn: Option<&str>,
    force_enabled: bool,
) -> Result<Option<Value>, ConfigError> {
    let enabled = force_enabled || p.tls != TlsMode::None;
    if !enabled {
        return Ok(None);
    }
    let mut tls = Map::new();
    tls.insert("enabled".to_string(), Value::Bool(true));
    if let Some(sni) = trim_opt(&p.sni) {
        tls.insert("server_name".to_string(), Value::String(sni));
    }
    tls.insert("insecure".to_string(), Value::Bool(p.allow_insecure));
    let alpn: Vec<String> = if !p.alpn.is_empty() {
        p.alpn
            .iter()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .collect()
    } else if let Some(d) = default_alpn {
        vec![d.to_string()]
    } else {
        Vec::new()
    };
    if !alpn.is_empty() {
        tls.insert("alpn".to_string(), json!(alpn));
    }
    let fingerprint = trim_opt(&p.fingerprint).or_else(|| {
        if p.tls == TlsMode::Reality {
            Some("chrome".to_string())
        } else {
            None
        }
    });
    if let Some(fp) = fingerprint {
        tls.insert(
            "utls".to_string(),
            json!({ "enabled": true, "fingerprint": fp }),
        );
    }
    if p.tls == TlsMode::Reality {
        let pk_raw = trim_opt(&p.public_key)
            .ok_or_else(|| ConfigError::InvalidProfile("reality requires a public key".into()))?;
        let pk = normalize_reality_key_raw(&pk_raw).map_err(ConfigError::InvalidProfile)?;
        let mut reality = Map::new();
        reality.insert("enabled".to_string(), Value::Bool(true));
        reality.insert("public_key".to_string(), Value::String(pk));
        reality.insert(
            "short_id".to_string(),
            Value::String(p.short_id.clone().unwrap_or_default()),
        );
        tls.insert("reality".to_string(), Value::Object(reality));
    }
    Ok(Some(Value::Object(tls)))
}

enum SingboxNode {
    Outbound(Value),
    Endpoint(Value),
}

fn singbox_outbound(p: &Profile, tag: &str) -> Result<SingboxNode, ConfigError> {
    sing_box_supported(p).map_err(ConfigError::Unsupported)?;
    let mut m = Map::new();
    insert_str(&mut m, "tag", tag);
    insert_str(&mut m, "server", p.address.trim());
    m.insert("server_port".to_string(), json!(p.port));

    match p.protocol {
        Protocol::Vless => {
            insert_str(&mut m, "type", "vless");
            insert_str(&mut m, "uuid", p.uuid.as_deref().unwrap_or("").trim());
            if let Some(flow) = trim_opt(&p.flow)
                && !flow.eq_ignore_ascii_case("none")
            {
                m.insert("flow".to_string(), Value::String(flow));
            }
            if let Some(tls) = singbox_tls_object(p, None, false)? {
                m.insert("tls".to_string(), tls);
            }
            if let Some(t) = singbox_transport(p)? {
                m.insert("transport".to_string(), t);
            }
        }
        Protocol::Vmess => {
            insert_str(&mut m, "type", "vmess");
            insert_str(&mut m, "uuid", p.uuid.as_deref().unwrap_or("").trim());
            m.insert("alter_id".to_string(), json!(p.alter_id));
            let security = trim_opt(&p.encryption).unwrap_or_else(|| "auto".to_string());
            m.insert("security".to_string(), Value::String(security));
            if let Some(tls) = singbox_tls_object(p, None, false)? {
                m.insert("tls".to_string(), tls);
            }
            if let Some(t) = singbox_transport(p)? {
                m.insert("transport".to_string(), t);
            }
        }
        Protocol::Trojan => {
            insert_str(&mut m, "type", "trojan");
            insert_str(
                &mut m,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            if let Some(tls) = singbox_tls_object(p, None, false)? {
                m.insert("tls".to_string(), tls);
            }
            if let Some(t) = singbox_transport(p)? {
                m.insert("transport".to_string(), t);
            }
        }
        Protocol::Shadowsocks => {
            insert_str(&mut m, "type", "shadowsocks");
            insert_str(
                &mut m,
                "method",
                p.method
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase(),
            );
            insert_str(
                &mut m,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            if let Some(plugin) = trim_opt(&p.plugin) {
                let plugin = if plugin.eq_ignore_ascii_case("simple-obfs") {
                    "obfs-local".to_string()
                } else {
                    plugin
                };
                m.insert("plugin".to_string(), Value::String(plugin));
                if let Some(opts) = trim_opt(&p.plugin_opts) {
                    m.insert("plugin_opts".to_string(), Value::String(opts));
                }
            }
        }
        Protocol::Hysteria2 => {
            insert_str(&mut m, "type", "hysteria2");
            insert_str(
                &mut m,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            if let Some(up) = p.up_mbps {
                m.insert("up_mbps".to_string(), json!(up));
            }
            if let Some(down) = p.down_mbps {
                m.insert("down_mbps".to_string(), json!(down));
            }
            if let Some(obfs) = trim_opt(&p.obfs)
                && obfs.eq_ignore_ascii_case("salamander")
            {
                let pwd = p.obfs_password.clone().unwrap_or_default();
                m.insert(
                    "obfs".to_string(),
                    json!({ "type": "salamander", "password": pwd }),
                );
            }
            if let Some(ports) = trim_opt(&p.ports) {
                let ranges = hy2_server_ports(&ports).map_err(ConfigError::InvalidProfile)?;
                m.insert("server_ports".to_string(), json!(ranges));
            }
            if let Some(tls) = singbox_tls_object(p, Some("h3"), true)? {
                m.insert("tls".to_string(), tls);
            }
        }
        Protocol::Tuic => {
            insert_str(&mut m, "type", "tuic");
            insert_str(&mut m, "uuid", p.uuid.as_deref().unwrap_or("").trim());
            insert_str(
                &mut m,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            insert_opt_str(&mut m, "congestion_control", &p.congestion_control);
            insert_opt_str(&mut m, "udp_relay_mode", &p.udp_relay_mode);
            if let Some(tls) = singbox_tls_object(p, Some("h3"), true)? {
                m.insert("tls".to_string(), tls);
            }
        }
        Protocol::AnyTls => {
            insert_str(&mut m, "type", "anytls");
            insert_str(
                &mut m,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            if let Some(tls) = singbox_tls_object(p, None, true)? {
                m.insert("tls".to_string(), tls);
            }
        }
        Protocol::Socks => {
            insert_str(&mut m, "type", "socks");
            insert_str(&mut m, "version", "5");
            insert_opt_str(&mut m, "username", &p.username);
            insert_opt_str(&mut m, "password", &p.password);
        }
        Protocol::Http => {
            insert_str(&mut m, "type", "http");
            insert_opt_str(&mut m, "username", &p.username);
            insert_opt_str(&mut m, "password", &p.password);
            if let Some(tls) = singbox_tls_object(p, None, false)? {
                m.insert("tls".to_string(), tls);
            }
        }
        Protocol::WireGuard => return singbox_wireguard_endpoint(p, tag),
        other => {
            return Err(ConfigError::Unsupported(format!(
                "{} is not supported by sing-box",
                other.label()
            )));
        }
    }
    Ok(SingboxNode::Outbound(Value::Object(m)))
}

fn singbox_wireguard_endpoint(p: &Profile, tag: &str) -> Result<SingboxNode, ConfigError> {
    sing_box_supported(p).map_err(ConfigError::Unsupported)?;
    let mut m = Map::new();
    insert_str(&mut m, "type", "wireguard");
    insert_str(&mut m, "tag", tag);
    let addresses: Vec<String> = p
        .local_address
        .iter()
        .map(|a| normalize_cidr(a))
        .filter(|a| !a.is_empty())
        .collect();
    m.insert("address".to_string(), json!(addresses));
    let private_key = normalize_wg_key_raw(p.private_key.as_deref().unwrap_or(""))
        .map_err(ConfigError::InvalidProfile)?;
    m.insert("private_key".to_string(), Value::String(private_key));
    if let Some(mtu) = p.mtu.filter(|v| *v > 0) {
        m.insert("mtu".to_string(), json!(mtu));
    }
    let peer_public = normalize_wg_key_raw(p.peer_public_key.as_deref().unwrap_or(""))
        .map_err(ConfigError::InvalidProfile)?;
    let mut peer = Map::new();
    insert_str(&mut peer, "address", p.address.trim());
    peer.insert("port".to_string(), json!(p.port));
    peer.insert("public_key".to_string(), Value::String(peer_public));
    peer.insert("allowed_ips".to_string(), json!(["0.0.0.0/0", "::/0"]));
    if let Some(psk) = trim_opt(&p.preshared_key) {
        let psk = normalize_wg_key_raw(&psk).map_err(ConfigError::InvalidProfile)?;
        peer.insert("pre_shared_key".to_string(), Value::String(psk));
    }
    if !p.reserved.is_empty() {
        // sing-box accepts `reserved` as a byte list on the peer.
        peer.insert("reserved".to_string(), json!(p.reserved));
    }
    m.insert("peers".to_string(), json!([Value::Object(peer)]));
    Ok(SingboxNode::Endpoint(Value::Object(m)))
}

fn singbox_base_inbound(mixed_port: u16) -> Value {
    json!({
        "type": "mixed",
        "tag": "mixed-in",
        "listen": "127.0.0.1",
        "listen_port": mixed_port
    })
}

/// Build a multi-profile sing-box config with a `selector` tagged `proxy`,
/// mixed inbound, Clash API, WireGuard endpoints and route rules.
pub fn build_singbox_pool(
    profiles: &[Profile],
    opts: &PoolOptions<'_>,
) -> Result<Value, ConfigError> {
    let mut used_tags: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut outbounds: Vec<Value> = Vec::new();
    let mut endpoints: Vec<Value> = Vec::new();
    let mut node_tags: Vec<String> = Vec::new();
    let mut active_match: Option<String> = None;

    for profile in profiles {
        if sing_box_supported(profile).is_err() {
            continue;
        }
        let base = if profile.id.trim().is_empty() {
            profile.compute_id()
        } else {
            profile.id.trim().to_string()
        };
        let mut tag = base.clone();
        let mut n = 2usize;
        while used_tags.contains(&tag) {
            tag = format!("{base}-{n}");
            n += 1;
        }
        used_tags.insert(tag.clone());
        let node = singbox_outbound(profile, &tag)?;
        match node {
            SingboxNode::Outbound(v) => outbounds.push(v),
            SingboxNode::Endpoint(v) => endpoints.push(v),
        }
        node_tags.push(tag.clone());
        if (opts.active_tag == Some(base.as_str()) || opts.active_tag == Some(tag.as_str()))
            && active_match.is_none()
        {
            active_match = Some(tag);
        }
    }
    if node_tags.is_empty() {
        return Err(ConfigError::NoProfiles);
    }
    let active = active_match.unwrap_or_else(|| node_tags[0].clone());
    let mut selector_outs = vec![active.clone()];
    for tag in &node_tags {
        if tag != &active {
            selector_outs.push(tag.clone());
        }
    }
    let selector = json!({
        "type": "selector",
        "tag": "proxy",
        "outbounds": selector_outs,
        "default": active
    });

    let mut all_outbounds = vec![selector];
    all_outbounds.extend(outbounds);
    all_outbounds.push(json!({ "type": "direct", "tag": "direct" }));

    let mut rules = vec![json!({ "action": "sniff" })];
    if opts.bypass_lan {
        rules.push(json!({ "ip_is_private": true, "outbound": "direct" }));
    }

    let mut root = Map::new();
    root.insert("log".to_string(), json!({ "level": "warn" }));
    root.insert(
        "experimental".to_string(),
        json!({
            "clash_api": {
                "external_controller": format!("127.0.0.1:{}", opts.api_port)
            }
        }),
    );
    root.insert(
        "inbounds".to_string(),
        json!([singbox_base_inbound(opts.mixed_port)]),
    );
    root.insert("outbounds".to_string(), Value::Array(all_outbounds));
    if !endpoints.is_empty() {
        root.insert("endpoints".to_string(), Value::Array(endpoints));
    }
    root.insert(
        "route".to_string(),
        json!({ "rules": rules, "final": "proxy" }),
    );
    Ok(Value::Object(root))
}

/// Convenience single-profile sing-box config (used if the pool fails to start).
pub fn build_singbox_single(profile: &Profile, opts: &SingleOptions) -> Result<Value, ConfigError> {
    sing_box_supported(profile).map_err(ConfigError::Unsupported)?;
    let mut root = Map::new();
    root.insert("log".to_string(), json!({ "level": "warn" }));
    root.insert(
        "inbounds".to_string(),
        json!([singbox_base_inbound(opts.mixed_port)]),
    );
    let rules = vec![json!({ "action": "sniff" })];
    let node = singbox_outbound(profile, "proxy")?;
    match node {
        SingboxNode::Outbound(v) => {
            root.insert(
                "outbounds".to_string(),
                json!([v, { "type": "direct", "tag": "direct" }]),
            );
        }
        SingboxNode::Endpoint(v) => {
            root.insert("endpoints".to_string(), json!([v]));
            root.insert(
                "outbounds".to_string(),
                json!([{ "type": "direct", "tag": "direct" }]),
            );
        }
    }
    root.insert(
        "route".to_string(),
        json!({ "rules": rules, "final": "proxy" }),
    );
    Ok(Value::Object(root))
}

// ---------------------------------------------------------------------------
// Xray

fn xray_settings(p: &Profile) -> Result<Value, ConfigError> {
    let address = p.address.trim();
    let port = p.port;
    match p.protocol {
        Protocol::Vless => {
            let uuid = p.uuid.as_deref().unwrap_or("").trim();
            let encryption = trim_opt(&p.encryption).unwrap_or_else(|| "none".to_string());
            let mut user = Map::new();
            insert_str(&mut user, "id", uuid);
            insert_str(&mut user, "encryption", encryption);
            if let Some(flow) = trim_opt(&p.flow)
                && !flow.eq_ignore_ascii_case("none")
            {
                user.insert("flow".to_string(), Value::String(flow));
            }
            Ok(json!({
                "vnext": [{
                    "address": address,
                    "port": port,
                    "users": [Value::Object(user)]
                }]
            }))
        }
        Protocol::Vmess => {
            let uuid = p.uuid.as_deref().unwrap_or("").trim();
            let security = trim_opt(&p.encryption).unwrap_or_else(|| "auto".to_string());
            Ok(json!({
                "vnext": [{
                    "address": address,
                    "port": port,
                    "users": [{
                        "id": uuid,
                        "alterId": p.alter_id,
                        "security": security
                    }]
                }]
            }))
        }
        Protocol::Trojan => {
            let mut server = Map::new();
            insert_str(&mut server, "address", address);
            server.insert("port".to_string(), json!(port));
            insert_str(
                &mut server,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            Ok(json!({ "servers": [Value::Object(server)] }))
        }
        Protocol::Shadowsocks => {
            let mut server = Map::new();
            insert_str(&mut server, "address", address);
            server.insert("port".to_string(), json!(port));
            insert_str(
                &mut server,
                "method",
                p.method
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase(),
            );
            insert_str(
                &mut server,
                "password",
                p.password.as_deref().unwrap_or("").trim(),
            );
            if let Some(plugin) = trim_opt(&p.plugin) {
                let plugin = if plugin.eq_ignore_ascii_case("simple-obfs") {
                    "obfs-local".to_string()
                } else {
                    plugin
                };
                server.insert("plugin".to_string(), Value::String(plugin));
                if let Some(opts) = trim_opt(&p.plugin_opts) {
                    server.insert("pluginOpts".to_string(), Value::String(opts));
                }
            }
            Ok(json!({ "servers": [Value::Object(server)] }))
        }
        Protocol::Socks => {
            let mut server = Map::new();
            insert_str(&mut server, "address", address);
            server.insert("port".to_string(), json!(port));
            if nonempty(&p.username) || nonempty(&p.password) {
                server.insert(
                    "users".to_string(),
                    json!([{
                        "user": p.username.clone().unwrap_or_default(),
                        "pass": p.password.clone().unwrap_or_default()
                    }]),
                );
            }
            Ok(json!({ "servers": [Value::Object(server)] }))
        }
        Protocol::Http => {
            let mut server = Map::new();
            insert_str(&mut server, "address", address);
            server.insert("port".to_string(), json!(port));
            if nonempty(&p.username) || nonempty(&p.password) {
                server.insert(
                    "users".to_string(),
                    json!([{
                        "user": p.username.clone().unwrap_or_default(),
                        "pass": p.password.clone().unwrap_or_default()
                    }]),
                );
            }
            Ok(json!({ "servers": [Value::Object(server)] }))
        }
        other => Err(ConfigError::Unsupported(format!(
            "{} is not supported by the Xray builder",
            other.label()
        ))),
    }
}

fn xray_stream_settings(p: &Profile) -> Result<Value, ConfigError> {
    let network = normalize_network(&p.network);
    let mut stream = Map::new();
    insert_str(&mut stream, "network", network.clone());
    let security = match p.tls {
        TlsMode::None => "none",
        TlsMode::Tls => "tls",
        TlsMode::Reality => "reality",
    };
    insert_str(&mut stream, "security", security);

    if p.tls == TlsMode::Tls {
        let mut ts = Map::new();
        if let Some(sni) = trim_opt(&p.sni) {
            insert_str(&mut ts, "serverName", sni);
        }
        if !p.alpn.is_empty() {
            ts.insert("alpn".to_string(), json!(p.alpn));
        }
        if let Some(fp) = trim_opt(&p.fingerprint) {
            insert_str(&mut ts, "fingerprint", fp);
        }
        // Xray 26 removed `allowInsecure`; see contract follow-up note.
        stream.insert("tlsSettings".to_string(), Value::Object(ts));
    } else if p.tls == TlsMode::Reality {
        let pk_raw = trim_opt(&p.public_key)
            .ok_or_else(|| ConfigError::InvalidProfile("reality requires a public key".into()))?;
        let pk = normalize_reality_key_raw(&pk_raw).map_err(ConfigError::InvalidProfile)?;
        let mut rs = Map::new();
        if let Some(sni) = trim_opt(&p.sni) {
            insert_str(&mut rs, "serverName", sni);
        }
        let fp = trim_opt(&p.fingerprint).unwrap_or_else(|| "chrome".to_string());
        insert_str(&mut rs, "fingerprint", fp);
        insert_str(&mut rs, "publicKey", pk);
        if let Some(sid) = &p.short_id {
            insert_str(&mut rs, "shortId", sid.clone());
        }
        if let Some(spx) = trim_opt(&p.spider_x) {
            insert_str(&mut rs, "spiderX", spx);
        }
        if let Some(mldsa) = trim_opt(&p.mldsa65_verify) {
            insert_str(&mut rs, "mldsa65Verify", mldsa);
        }
        stream.insert("realitySettings".to_string(), Value::Object(rs));
    }

    match network.as_str() {
        "tcp" => {
            if let Some(ht) = trim_opt(&p.header_type)
                && !ht.eq_ignore_ascii_case("none")
            {
                let mut header = Map::new();
                insert_str(&mut header, "type", ht.to_ascii_lowercase());
                if ht.eq_ignore_ascii_case("http") {
                    let mut request = Map::new();
                    let path = p.path.clone().unwrap_or_else(|| "/".to_string());
                    request.insert("path".to_string(), json!([path]));
                    if let Some(host) = trim_opt(&p.host) {
                        request.insert("headers".to_string(), json!({ "Host": [host] }));
                    }
                    header.insert("request".to_string(), Value::Object(request));
                }
                stream.insert(
                    "tcpSettings".to_string(),
                    json!({ "header": Value::Object(header) }),
                );
            }
        }
        "ws" => {
            let mut ws = Map::new();
            ws.insert(
                "path".to_string(),
                Value::String(p.path.clone().unwrap_or_else(|| "/".to_string())),
            );
            if let Some(host) = trim_opt(&p.host) {
                ws.insert("headers".to_string(), json!({ "Host": host }));
            }
            stream.insert("wsSettings".to_string(), Value::Object(ws));
        }
        "grpc" => {
            let mut grpc = Map::new();
            grpc.insert(
                "serviceName".to_string(),
                Value::String(p.service_name.clone().unwrap_or_default()),
            );
            if let Some(host) = trim_opt(&p.host) {
                insert_str(&mut grpc, "authority", host);
            }
            if let Some(mode) = trim_opt(&p.mode)
                && mode.eq_ignore_ascii_case("multi")
            {
                grpc.insert("multiMode".to_string(), Value::Bool(true));
            }
            stream.insert("grpcSettings".to_string(), Value::Object(grpc));
        }
        "xhttp" => {
            let mut xhttp = Map::new();
            if let Some(path) = trim_opt(&p.path) {
                insert_str(&mut xhttp, "path", path);
            }
            if let Some(host) = trim_opt(&p.host) {
                insert_str(&mut xhttp, "host", host);
            }
            if let Some(mode) = trim_opt(&p.mode) {
                insert_str(&mut xhttp, "mode", mode);
            }
            if let Some(extra) = trim_opt(&p.xhttp_extra) {
                let parsed: Value = serde_json::from_str(&extra).map_err(|e| {
                    ConfigError::InvalidProfile(format!("xhttp extra is not valid JSON: {e}"))
                })?;
                if !parsed.is_object() {
                    return Err(ConfigError::InvalidProfile(
                        "xhttp extra must be a JSON object".to_string(),
                    ));
                }
                xhttp.insert("extra".to_string(), parsed);
            }
            stream.insert("xhttpSettings".to_string(), Value::Object(xhttp));
        }
        "httpupgrade" => {
            let mut hu = Map::new();
            hu.insert(
                "path".to_string(),
                Value::String(p.path.clone().unwrap_or_else(|| "/".to_string())),
            );
            if let Some(host) = trim_opt(&p.host) {
                insert_str(&mut hu, "host", host);
            }
            stream.insert("httpupgradeSettings".to_string(), Value::Object(hu));
        }
        other => {
            return Err(ConfigError::Unsupported(format!(
                "transport '{other}' is not supported by the Xray builder"
            )));
        }
    }
    Ok(Value::Object(stream))
}

/// Build a single-profile Xray config: mixed inbound + one `proxy` outbound.
pub fn build_xray_single(profile: &Profile, opts: &SingleOptions) -> Result<Value, ConfigError> {
    xray_supported(profile).map_err(ConfigError::Unsupported)?;
    let protocol = match profile.protocol {
        Protocol::Vless => "vless",
        Protocol::Vmess => "vmess",
        Protocol::Trojan => "trojan",
        Protocol::Shadowsocks => "shadowsocks",
        Protocol::Socks => "socks",
        Protocol::Http => "http",
        other => {
            return Err(ConfigError::Unsupported(format!(
                "{} is not supported by the Xray builder",
                other.label()
            )));
        }
    };
    let outbound = json!({
        "tag": "proxy",
        "protocol": protocol,
        "settings": xray_settings(profile)?,
        "streamSettings": xray_stream_settings(profile)?
    });
    Ok(json!({
        "log": { "loglevel": "warning" },
        "inbounds": [{
            "tag": "mixed-in",
            "listen": "127.0.0.1",
            "port": opts.mixed_port,
            "protocol": "mixed",
            "settings": { "udp": true }
        }],
        "outbounds": [outbound]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    const UUID: &str = "11111111-2222-3333-4444-555555555555";
    const PBK: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const STD_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    fn base(protocol: Protocol) -> Profile {
        Profile {
            protocol,
            address: "node.example.net".into(),
            port: 443,
            ..Profile::default()
        }
    }

    fn vless() -> Profile {
        Profile {
            uuid: Some(UUID.into()),
            encryption: Some("none".into()),
            ..base(Protocol::Vless)
        }
    }

    fn reality() -> Profile {
        Profile {
            tls: TlsMode::Reality,
            sni: Some("www.example.com".into()),
            fingerprint: Some("chrome".into()),
            public_key: Some(PBK.into()),
            short_id: Some("0123abcd".into()),
            spider_x: Some("/".into()),
            flow: Some("xtls-rprx-vision".into()),
            ..vless()
        }
    }

    fn vmess() -> Profile {
        Profile {
            uuid: Some(UUID.into()),
            encryption: Some("auto".into()),
            ..base(Protocol::Vmess)
        }
    }

    fn trojan() -> Profile {
        Profile {
            password: Some("synthetic-secret".into()),
            ..base(Protocol::Trojan)
        }
    }

    fn shadowsocks() -> Profile {
        Profile {
            method: Some("aes-256-gcm".into()),
            password: Some("synthetic-secret".into()),
            ..base(Protocol::Shadowsocks)
        }
    }

    fn hysteria2() -> Profile {
        Profile {
            password: Some("synthetic-secret".into()),
            tls: TlsMode::Tls,
            network: "quic".into(),
            ..base(Protocol::Hysteria2)
        }
    }

    fn tuic() -> Profile {
        Profile {
            uuid: Some(UUID.into()),
            password: Some("synthetic-secret".into()),
            tls: TlsMode::Tls,
            network: "quic".into(),
            ..base(Protocol::Tuic)
        }
    }

    fn wireguard() -> Profile {
        Profile {
            private_key: Some(STD_KEY.into()),
            peer_public_key: Some(STD_KEY.into()),
            local_address: vec!["172.16.0.2/32".into(), "fd00::2/128".into()],
            ..base(Protocol::WireGuard)
        }
    }

    fn anytls() -> Profile {
        Profile {
            password: Some("synthetic-secret".into()),
            tls: TlsMode::Tls,
            ..base(Protocol::AnyTls)
        }
    }

    fn pool_profiles() -> Vec<Profile> {
        let mut vless_ws = vless();
        vless_ws.id = "p-vless-ws".into();
        vless_ws.network = "ws".into();
        vless_ws.tls = TlsMode::Tls;
        vless_ws.sni = Some("ws.example.net".into());
        vless_ws.host = Some("cdn.example.net".into());
        vless_ws.path = Some("/ws".into());

        let mut r = reality();
        r.id = "p-reality".into();
        r.flow = Some("xtls-rprx-vision".into());

        let mut vm = vmess();
        vm.id = "p-vmess".into();
        vm.address = "vm.example.net".into();
        vm.network = "grpc".into();
        vm.service_name = Some("svc".into());
        vm.tls = TlsMode::Tls;
        vm.sni = Some("vm.example.net".into());

        let mut tr = trojan();
        tr.id = "p-trojan".into();
        tr.tls = TlsMode::Tls;
        tr.sni = Some("tr.example.net".into());

        let mut ss = shadowsocks();
        ss.id = "p-ss".into();
        ss.plugin = Some("obfs-local".into());
        ss.plugin_opts = Some("obfs=http;obfs-host=cdn.example.net".into());

        let mut hy = hysteria2();
        hy.id = "p-hy2".into();
        hy.obfs = Some("salamander".into());
        hy.obfs_password = Some("obfsp".into());
        hy.ports = Some("20000-30000".into());
        hy.sni = Some("hy2.example.net".into());
        hy.alpn = vec!["h3".into()];

        let mut tu = tuic();
        tu.id = "p-tuic".into();
        tu.sni = Some("tuic.example.net".into());
        tu.congestion_control = Some("bbr".into());
        tu.udp_relay_mode = Some("native".into());

        let mut any = anytls();
        any.id = "p-anytls".into();
        any.sni = Some("any.example.net".into());

        let mut socks = base(Protocol::Socks);
        socks.id = "p-socks".into();
        socks.port = 1080;
        socks.username = Some("u".into());
        socks.password = Some("p".into());

        let mut http = base(Protocol::Http);
        http.id = "p-http".into();
        http.port = 8443;
        http.tls = TlsMode::Tls;
        http.username = Some("u".into());
        http.password = Some("p".into());

        let mut wg = wireguard();
        wg.id = "p-wg".into();
        wg.address = "wg.example.net".into();
        wg.port = 51820;
        wg.reserved = vec![1, 2, 3];

        vec![vless_ws, r, vm, tr, ss, hy, tu, any, socks, http, wg]
    }

    #[test]
    fn support_matrix() {
        assert!(sing_box_supported(&vless()).is_ok());
        assert!(sing_box_supported(&vmess()).is_ok());
        assert!(sing_box_supported(&trojan()).is_ok());
        assert!(sing_box_supported(&shadowsocks()).is_ok());
        assert!(sing_box_supported(&hysteria2()).is_ok());
        assert!(sing_box_supported(&tuic()).is_ok());
        assert!(sing_box_supported(&anytls()).is_ok());
        assert!(sing_box_supported(&wireguard()).is_ok());
        assert!(sing_box_supported(&base(Protocol::Socks)).is_ok());
        assert!(sing_box_supported(&base(Protocol::Http)).is_ok());

        let mut xhttp = vless();
        xhttp.network = "xhttp".into();
        assert!(sing_box_supported(&xhttp).is_err());
        assert!(xray_supported(&xhttp).is_ok());
        assert!(xray_required(&xhttp));
        assert!(is_connectable(&xhttp));

        let mut enc = vless();
        enc.encryption = Some(format!("mlkem768x25519plus.native.0rtt.{PBK}"));
        assert!(sing_box_supported(&enc).is_err());
        assert!(xray_supported(&enc).is_ok());
        assert!(xray_required(&enc));

        let mut tcp_http = vless();
        tcp_http.header_type = Some("http".into());
        assert!(sing_box_supported(&tcp_http).is_err());
        assert!(xray_supported(&tcp_http).is_ok());
        assert!(xray_required(&tcp_http));

        // Unsupported everywhere.
        for proto in [
            Protocol::ShadowsocksR,
            Protocol::Hysteria,
            Protocol::Naive,
            Protocol::Custom,
        ] {
            let mut p = base(proto);
            p.method = Some("aes-256-cfb".into());
            p.password = Some("x".into());
            p.username = Some("u".into());
            assert!(sing_box_supported(&p).is_err(), "{proto:?}");
            assert!(xray_supported(&p).is_err(), "{proto:?}");
            assert!(!xray_required(&p), "{proto:?}");
            assert!(!is_connectable(&p), "{proto:?}");
        }

        // Broken profiles.
        let mut no_addr = vless();
        no_addr.address = " ".into();
        assert!(sing_box_supported(&no_addr).is_err());
        assert!(!is_connectable(&no_addr));
        let mut zero_port = vless();
        zero_port.port = 0;
        assert!(sing_box_supported(&zero_port).is_err());
        let no_uuid = base(Protocol::Vless);
        assert!(sing_box_supported(&no_uuid).is_err());
        let no_pass = base(Protocol::Trojan);
        assert!(sing_box_supported(&no_pass).is_err());
        let mut bad_reality = reality();
        bad_reality.public_key = None;
        assert!(sing_box_supported(&bad_reality).is_err());
        let mut bad_reality_key = reality();
        bad_reality_key.public_key = Some("not-base64!".into());
        assert!(sing_box_supported(&bad_reality_key).is_err());
        let mut bad_wg = wireguard();
        bad_wg.private_key = Some("short".into());
        assert!(sing_box_supported(&bad_wg).is_err());
        let mut bad_hy2_ports = hysteria2();
        bad_hy2_ports.ports = Some("not-ports".into());
        assert!(sing_box_supported(&bad_hy2_ports).is_err());

        let mut h2 = vless();
        h2.network = "http".into();
        assert!(sing_box_supported(&h2).is_ok());
        assert!(xray_supported(&h2).is_err());
        assert!(!xray_required(&h2));
        assert!(is_connectable(&h2));

        assert!(!xray_required(&vless()));
        let mut socks = base(Protocol::Socks);
        socks.tls = TlsMode::Tls;
        // Socks with TLS is ignored by sing-box builder; still connectable.
        assert!(is_connectable(&socks));
    }

    #[test]
    fn pool_shape_and_selector() {
        let profiles = pool_profiles();
        let opts = PoolOptions {
            mixed_port: 20808,
            api_port: 20809,
            active_tag: Some("p-tuic"),
            bypass_lan: true,
        };
        let cfg = build_singbox_pool(&profiles, &opts).unwrap();
        assert_eq!(cfg["log"]["level"], "warn");
        assert_eq!(
            cfg["experimental"]["clash_api"]["external_controller"],
            "127.0.0.1:20809"
        );
        assert_eq!(cfg["inbounds"][0]["type"], "mixed");
        assert_eq!(cfg["inbounds"][0]["listen_port"], 20808);

        let outs = cfg["outbounds"].as_array().unwrap();
        assert_eq!(outs[0]["type"], "selector");
        assert_eq!(outs[0]["tag"], "proxy");
        assert_eq!(outs[0]["default"], "p-tuic");
        let selector_tags: Vec<&str> = outs[0]["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(selector_tags[0], "p-tuic");
        assert!(selector_tags.contains(&"p-wg"));
        assert_eq!(selector_tags.len(), profiles.len());
        assert_eq!(outs.last().unwrap()["type"], "direct");
        assert_eq!(outs.last().unwrap()["tag"], "direct");

        // WireGuard is an endpoint, not an outbound, but is in the selector.
        let endpoints = cfg["endpoints"].as_array().unwrap();
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0]["type"], "wireguard");
        assert_eq!(endpoints[0]["tag"], "p-wg");
        assert_eq!(
            endpoints[0]["address"],
            json!(["172.16.0.2/32", "fd00::2/128"])
        );
        assert_eq!(endpoints[0]["private_key"], STD_KEY);
        let peer = &endpoints[0]["peers"][0];
        assert_eq!(peer["address"], "wg.example.net");
        assert_eq!(peer["port"], 51820);
        assert_eq!(peer["public_key"], STD_KEY);
        assert_eq!(peer["allowed_ips"], json!(["0.0.0.0/0", "::/0"]));
        assert_eq!(peer["reserved"], json!([1, 2, 3]));
        assert!(peer.get("pre_shared_key").is_none());
        let regular_tags: Vec<&str> = outs[1..outs.len() - 1]
            .iter()
            .map(|v| v["tag"].as_str().unwrap())
            .collect();
        assert!(!regular_tags.contains(&"p-wg"));
        assert_eq!(regular_tags.len(), profiles.len() - 1);

        assert_eq!(
            cfg["route"]["rules"],
            json!([{"action":"sniff"},{"ip_is_private":true,"outbound":"direct"}])
        );
        assert_eq!(cfg["route"]["final"], "proxy");

        // bypass_lan = false removes private rule; unknown active falls back to first.
        let opts2 = PoolOptions {
            bypass_lan: false,
            active_tag: Some("does-not-exist"),
            ..opts
        };
        let cfg2 = build_singbox_pool(&profiles, &opts2).unwrap();
        assert_eq!(cfg2["route"]["rules"], json!([{"action":"sniff"}]));
        assert_eq!(cfg2["outbounds"][0]["default"], "p-vless-ws");
        assert_eq!(cfg2["outbounds"][0]["outbounds"][0], "p-vless-ws");
    }

    #[test]
    fn pool_skips_unsupported_duplicates_and_errors_when_empty() {
        let mut unsupported = vless();
        unsupported.network = "xhttp".into();
        unsupported.id = "p-xhttp".into();
        let mut good = vless();
        good.id = "p-good".into();
        let mut dup = good.clone();
        dup.remarks = "Duplicate".into();
        let cfg = build_singbox_pool(
            &[unsupported.clone(), good.clone(), dup],
            &PoolOptions::default(),
        )
        .unwrap();
        let outs = cfg["outbounds"].as_array().unwrap();
        // selector + 1 good node + direct; duplicate id got a unique suffix.
        let tags: Vec<&str> = outs.iter().map(|o| o["tag"].as_str().unwrap()).collect();
        assert_eq!(tags.len(), 4);
        assert_eq!(tags[0], "proxy");
        assert_eq!(tags[1], "p-good");
        assert_eq!(tags[2], "p-good-2");
        assert_eq!(tags[3], "direct");
        assert_eq!(outs[0]["outbounds"], json!(["p-good", "p-good-2"]));

        let err = build_singbox_pool(&[unsupported], &PoolOptions::default()).unwrap_err();
        assert_eq!(err, ConfigError::NoProfiles);
        assert!(build_singbox_pool(&[], &PoolOptions::default()).is_err());
    }

    #[test]
    fn singbox_node_details() {
        // VLESS reality: pbk normalized to unpadded URL-safe, fingerprint default.
        let mut r = reality();
        r.public_key = Some(format!("{PBK}=")); // padded input
        r.fingerprint = None;
        let out = match singbox_outbound(&r, "r").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!("expected outbound"),
        };
        assert_eq!(out["type"], "vless");
        assert_eq!(out["flow"], "xtls-rprx-vision");
        assert_eq!(out["tls"]["enabled"], true);
        assert_eq!(out["tls"]["server_name"], "www.example.com");
        assert_eq!(out["tls"]["insecure"], false);
        assert_eq!(out["tls"]["utls"]["enabled"], true);
        assert_eq!(out["tls"]["utls"]["fingerprint"], "chrome");
        assert_eq!(out["tls"]["reality"]["enabled"], true);
        assert_eq!(out["tls"]["reality"]["public_key"], PBK);
        assert_eq!(out["tls"]["reality"]["short_id"], "0123abcd");

        // VMess ws/gRPC fields.
        let mut vm = vmess();
        vm.network = "grpc".to_string();
        vm.service_name = Some("svc".into());
        vm.alter_id = 0;
        let out = match singbox_outbound(&vm, "v").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "vmess");
        assert_eq!(out["alter_id"], 0);
        assert_eq!(out["security"], "auto");
        assert_eq!(out["transport"]["type"], "grpc");
        assert_eq!(out["transport"]["service_name"], "svc");

        // Shadowsocks plugin alias + opts.
        let mut ss = shadowsocks();
        ss.plugin = Some("simple-obfs".into());
        ss.plugin_opts = Some("obfs=http;obfs-host=cdn.example.net".into());
        let out = match singbox_outbound(&ss, "ss").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "shadowsocks");
        assert_eq!(out["method"], "aes-256-gcm");
        assert_eq!(out["password"], "synthetic-secret");
        assert_eq!(out["plugin"], "obfs-local");
        assert_eq!(out["plugin_opts"], "obfs=http;obfs-host=cdn.example.net");

        // Hysteria2 obfs, ports, alpn default.
        let mut hy = hysteria2();
        hy.obfs = Some("salamander".into());
        hy.obfs_password = Some("obfsp".into());
        hy.ports = Some("20000-30000".into());
        hy.up_mbps = Some(50);
        hy.down_mbps = Some(100);
        let out = match singbox_outbound(&hy, "hy").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "hysteria2");
        assert_eq!(out["obfs"], json!({"type":"salamander","password":"obfsp"}));
        assert_eq!(out["server_ports"], json!(["20000:30000"]));
        assert_eq!(out["up_mbps"], 50);
        assert_eq!(out["down_mbps"], 100);
        assert_eq!(out["tls"]["enabled"], true);
        assert_eq!(out["tls"]["alpn"], json!(["h3"]));

        // TUIC defaults alpn h3, protocol fields.
        let mut tu = tuic();
        tu.congestion_control = Some("bbr".into());
        tu.udp_relay_mode = Some("native".into());
        let out = match singbox_outbound(&tu, "tu").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "tuic");
        assert_eq!(out["uuid"], UUID);
        assert_eq!(out["congestion_control"], "bbr");
        assert_eq!(out["udp_relay_mode"], "native");
        assert_eq!(out["tls"]["alpn"], json!(["h3"]));

        // AnyTLS forced TLS.
        let mut any = anytls();
        any.sni = Some("any.example.net".into());
        let out = match singbox_outbound(&any, "any").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "anytls");
        assert_eq!(out["tls"]["enabled"], true);
        assert_eq!(out["tls"]["server_name"], "any.example.net");

        // Socks and HTTP.
        let mut socks = base(Protocol::Socks);
        socks.username = Some("u".into());
        socks.password = Some("p".into());
        let out = match singbox_outbound(&socks, "s").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "socks");
        assert_eq!(out["version"], "5");
        assert_eq!(out["username"], "u");
        let mut http = base(Protocol::Http);
        http.tls = TlsMode::Tls;
        http.sni = Some("proxy.example.net".into());
        let out = match singbox_outbound(&http, "h").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!(),
        };
        assert_eq!(out["type"], "http");
        assert_eq!(out["tls"]["enabled"], true);

        // WireGuard PSK present and reserved empty.
        let mut wg = wireguard();
        wg.preshared_key = Some(STD_KEY.into());
        wg.mtu = Some(1420);
        let out = match singbox_outbound(&wg, "wg").unwrap() {
            SingboxNode::Endpoint(v) => v,
            _ => panic!("expected endpoint"),
        };
        let peer = &out["peers"][0];
        assert_eq!(peer["pre_shared_key"], STD_KEY);
        assert!(peer.get("reserved").is_none());
        assert_eq!(out["mtu"], 1420);
    }

    #[test]
    fn singbox_single_shapes() {
        let opts = SingleOptions { mixed_port: 21000 };
        let cfg = build_singbox_single(&reality(), &opts).unwrap();
        assert_eq!(cfg["inbounds"][0]["listen_port"], 21000);
        assert_eq!(cfg["outbounds"][0]["tag"], "proxy");
        assert_eq!(cfg["outbounds"][0]["type"], "vless");
        assert_eq!(cfg["route"]["final"], "proxy");
        assert!(cfg.get("endpoints").is_none());

        let wg_cfg = build_singbox_single(&wireguard(), &opts).unwrap();
        assert_eq!(wg_cfg["endpoints"][0]["tag"], "proxy");
        assert_eq!(wg_cfg["outbounds"][0]["type"], "direct");
        assert_eq!(wg_cfg["route"]["final"], "proxy");

        let mut unsupported = vless();
        unsupported.network = "xhttp".into();
        assert!(matches!(
            build_singbox_single(&unsupported, &opts),
            Err(ConfigError::Unsupported(_))
        ));
    }

    #[test]
    fn xray_single_shape_vless_xhttp_reality() {
        let mut p = reality();
        p.network = "xhttp".into();
        p.path = Some("/assignment".into());
        p.host = Some("cdn.example.net".into());
        p.mode = Some("packet-up".into());
        p.xhttp_extra = Some(
            r#"{"xPaddingBytes":"100-1000","scMaxEachPostBytes":1000000,"xmux":{"maxConcurrency":"16-32"}}"#
                .into(),
        );
        p.mldsa65_verify = Some("synthetic-verify-key".into());
        p.public_key = Some(format!("{PBK}="));
        let cfg = build_xray_single(&p, &SingleOptions { mixed_port: 20808 }).unwrap();
        assert_eq!(cfg["log"]["loglevel"], "warning");
        let inbound = &cfg["inbounds"][0];
        assert_eq!(inbound["protocol"], "mixed");
        assert_eq!(inbound["listen"], "127.0.0.1");
        assert_eq!(inbound["port"], 20808);
        assert_eq!(inbound["settings"]["udp"], true);
        let out = &cfg["outbounds"][0];
        assert_eq!(out["tag"], "proxy");
        assert_eq!(out["protocol"], "vless");
        let user = &out["settings"]["vnext"][0]["users"][0];
        assert_eq!(user["id"], UUID);
        assert_eq!(user["encryption"], "none");
        assert_eq!(user["flow"], "xtls-rprx-vision");
        let stream = &out["streamSettings"];
        assert_eq!(stream["network"], "xhttp");
        assert_eq!(stream["security"], "reality");
        let rs = &stream["realitySettings"];
        assert_eq!(rs["serverName"], "www.example.com");
        assert_eq!(rs["fingerprint"], "chrome");
        assert_eq!(rs["publicKey"], PBK);
        assert_eq!(rs["shortId"], "0123abcd");
        assert_eq!(rs["spiderX"], "/");
        assert_eq!(rs["mldsa65Verify"], "synthetic-verify-key");
        let xs = &stream["xhttpSettings"];
        assert_eq!(xs["path"], "/assignment");
        assert_eq!(xs["host"], "cdn.example.net");
        assert_eq!(xs["mode"], "packet-up");
        assert_eq!(xs["extra"]["xPaddingBytes"], "100-1000");
        assert_eq!(xs["extra"]["scMaxEachPostBytes"], 1000000);
        assert_eq!(xs["extra"]["xmux"]["maxConcurrency"], "16-32");
    }

    #[test]
    fn xray_single_shape_other_protocols_and_transports() {
        let opts = SingleOptions::default();
        // tcp with http header + TLS
        let mut p = vless();
        p.tls = TlsMode::Tls;
        p.sni = Some("www.example.net".into());
        p.header_type = Some("http".into());
        p.host = Some("cdn.example.net".into());
        p.path = Some("/obfs".into());
        let cfg = build_xray_single(&p, &opts).unwrap();
        let stream = &cfg["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "tcp");
        assert_eq!(stream["security"], "tls");
        assert_eq!(stream["tlsSettings"]["serverName"], "www.example.net");
        assert!(stream["tlsSettings"].get("allowInsecure").is_none());
        assert_eq!(stream["tcpSettings"]["header"]["type"], "http");
        assert_eq!(
            stream["tcpSettings"]["header"]["request"]["path"],
            json!(["/obfs"])
        );
        assert_eq!(
            stream["tcpSettings"]["header"]["request"]["headers"]["Host"],
            json!(["cdn.example.net"])
        );

        // ws
        let mut ws = vless();
        ws.network = "ws".into();
        ws.tls = TlsMode::Tls;
        ws.path = Some("/ws".into());
        ws.host = Some("cdn.example.net".into());
        let cfg = build_xray_single(&ws, &opts).unwrap();
        let stream = &cfg["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "ws");
        assert_eq!(stream["wsSettings"]["path"], "/ws");
        assert_eq!(stream["wsSettings"]["headers"]["Host"], "cdn.example.net");

        // grpc
        let mut grpc = vless();
        grpc.network = "grpc".into();
        grpc.tls = TlsMode::Tls;
        grpc.service_name = Some("svc".into());
        grpc.host = Some("auth.example.net".into());
        grpc.mode = Some("multi".into());
        let cfg = build_xray_single(&grpc, &opts).unwrap();
        let gs = &cfg["outbounds"][0]["streamSettings"]["grpcSettings"];
        assert_eq!(gs["serviceName"], "svc");
        assert_eq!(gs["authority"], "auth.example.net");
        assert_eq!(gs["multiMode"], true);

        // httpupgrade
        let mut hu = vless();
        hu.network = "httpupgrade".into();
        hu.tls = TlsMode::Tls;
        hu.path = Some("/up".into());
        hu.host = Some("cdn.example.net".into());
        let cfg = build_xray_single(&hu, &opts).unwrap();
        let hs = &cfg["outbounds"][0]["streamSettings"]["httpupgradeSettings"];
        assert_eq!(hs["path"], "/up");
        assert_eq!(hs["host"], "cdn.example.net");

        // vless mlkem encryption passthrough
        let mut enc = vless();
        enc.encryption = Some(format!("mlkem768x25519plus.native.0rtt.{PBK}"));
        let cfg = build_xray_single(&enc, &opts).unwrap();
        assert_eq!(
            cfg["outbounds"][0]["settings"]["vnext"][0]["users"][0]["encryption"],
            format!("mlkem768x25519plus.native.0rtt.{PBK}")
        );

        // vmess
        let cfg = build_xray_single(&vmess(), &opts).unwrap();
        assert_eq!(cfg["outbounds"][0]["protocol"], "vmess");
        let u = &cfg["outbounds"][0]["settings"]["vnext"][0]["users"][0];
        assert_eq!(u["id"], UUID);
        assert_eq!(u["alterId"], 0);
        assert_eq!(u["security"], "auto");
        assert_eq!(cfg["outbounds"][0]["streamSettings"]["security"], "none");

        // trojan
        let mut tr = trojan();
        tr.tls = TlsMode::Tls;
        tr.sni = Some("tr.example.net".into());
        tr.alpn = vec!["h2".into(), "http/1.1".into()];
        let cfg = build_xray_single(&tr, &opts).unwrap();
        assert_eq!(cfg["outbounds"][0]["protocol"], "trojan");
        assert_eq!(
            cfg["outbounds"][0]["settings"]["servers"][0]["password"],
            "synthetic-secret"
        );
        assert_eq!(
            cfg["outbounds"][0]["streamSettings"]["tlsSettings"]["alpn"],
            json!(["h2", "http/1.1"])
        );

        // shadowsocks plugin
        let mut ss = shadowsocks();
        ss.plugin = Some("simple-obfs".into());
        ss.plugin_opts = Some("obfs=http;obfs-host=cdn.example.net".into());
        let cfg = build_xray_single(&ss, &opts).unwrap();
        let srv = &cfg["outbounds"][0]["settings"]["servers"][0];
        assert_eq!(srv["method"], "aes-256-gcm");
        assert_eq!(srv["plugin"], "obfs-local");
        assert_eq!(srv["pluginOpts"], "obfs=http;obfs-host=cdn.example.net");

        // socks + http
        let mut socks = base(Protocol::Socks);
        socks.username = Some("u".into());
        socks.password = Some("p".into());
        let cfg = build_xray_single(&socks, &opts).unwrap();
        assert_eq!(cfg["outbounds"][0]["protocol"], "socks");
        assert_eq!(
            cfg["outbounds"][0]["settings"]["servers"][0]["users"][0]["user"],
            "u"
        );
        let mut http = base(Protocol::Http);
        http.tls = TlsMode::Tls;
        http.sni = Some("proxy.example.net".into());
        let cfg = build_xray_single(&http, &opts).unwrap();
        assert_eq!(cfg["outbounds"][0]["protocol"], "http");
        assert_eq!(cfg["outbounds"][0]["streamSettings"]["network"], "tcp");
        assert_eq!(cfg["outbounds"][0]["streamSettings"]["security"], "tls");
    }

    #[test]
    fn xray_single_rejects_bad_extra_and_supports_matrix() {
        let mut bad = vless();
        bad.network = "xhttp".into();
        bad.xhttp_extra = Some("{not json".into());
        assert!(matches!(
            build_xray_single(&bad, &SingleOptions::default()),
            Err(ConfigError::InvalidProfile(_))
        ));
        bad.xhttp_extra = Some("[1,2]".into());
        assert!(matches!(
            build_xray_single(&bad, &SingleOptions::default()),
            Err(ConfigError::InvalidProfile(_))
        ));
        let mut xhttp = vless();
        xhttp.network = "xhttp".into();
        assert!(build_xray_single(&xhttp, &SingleOptions::default()).is_ok());
        let mut h2 = vless();
        h2.network = "http".into();
        assert!(!xray_required(&h2));
        assert!(build_xray_single(&h2, &SingleOptions::default()).is_err());
        let mut naive = base(Protocol::Naive);
        naive.username = Some("u".into());
        naive.password = Some("p".into());
        assert!(build_xray_single(&naive, &SingleOptions::default()).is_err());
    }

    // ---- binary validation when the cores exist ----

    static CONFIG_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn core_bin(rel: &str) -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        let path = PathBuf::from(home)
            .join(".local/share/v2rayN/bin")
            .join(rel);
        path.exists().then_some(path)
    }

    fn validate_with(bin: &PathBuf, args: &[&str], name: &str, cfg: &Value) -> bool {
        let n = CONFIG_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "bifrost-cfg-test-{}-{}-{}.json",
            std::process::id(),
            name,
            n
        ));
        std::fs::write(&path, serde_json::to_vec_pretty(cfg).unwrap()).unwrap();
        let output = Command::new(bin)
            .args(args)
            .arg(&path)
            .output()
            .expect("failed to run core binary");
        let _ = std::fs::remove_file(&path);
        if !output.status.success() {
            eprintln!(
                "core validation failed for {name}: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            return false;
        }
        true
    }

    fn validate_singbox(name: &str, cfg: &Value) -> bool {
        let Some(bin) = core_bin("sing_box/sing-box") else {
            return true;
        };
        validate_with(&bin, &["check", "-c"], name, cfg)
    }

    fn validate_xray(name: &str, cfg: &Value) -> bool {
        let Some(bin) = core_bin("xray/xray") else {
            return true;
        };
        validate_with(&bin, &["run", "-test", "-c"], name, cfg)
    }

    #[test]
    fn generated_singbox_configs_pass_core_check() {
        let pool = build_singbox_pool(
            &pool_profiles(),
            &PoolOptions {
                mixed_port: 21808,
                api_port: 21809,
                active_tag: None,
                bypass_lan: true,
            },
        )
        .unwrap();
        assert!(validate_singbox("pool", &pool));
        let single =
            build_singbox_single(&reality(), &SingleOptions { mixed_port: 21810 }).unwrap();
        assert!(validate_singbox("single-reality", &single));
        let wg = build_singbox_single(&wireguard(), &SingleOptions { mixed_port: 21811 }).unwrap();
        assert!(validate_singbox("single-wg", &wg));
        let hy = build_singbox_single(&hysteria2(), &SingleOptions::default()).unwrap();
        assert!(validate_singbox("single-hy2", &hy));
    }

    #[test]
    fn generated_xray_configs_pass_core_check() {
        let opts = SingleOptions { mixed_port: 21812 };
        // VLESS reality tcp
        let mut r = reality();
        r.flow = Some("xtls-rprx-vision".into());
        assert!(validate_xray(
            "reality",
            &build_xray_single(&r, &opts).unwrap()
        ));

        // VLESS xhttp reality with extra
        let mut x = reality();
        x.network = "xhttp".into();
        x.path = Some("/assignment".into());
        x.host = Some("cdn.example.net".into());
        x.mode = Some("auto".into());
        x.xhttp_extra = Some(r#"{"xPaddingBytes":"100-1000","scMaxEachPostBytes":1000000}"#.into());
        assert!(validate_xray(
            "xhttp",
            &build_xray_single(&x, &opts).unwrap()
        ));

        // VLESS mlkem encryption with synthetic valid-shaped key.
        let mut enc = vless();
        enc.encryption = Some(format!("mlkem768x25519plus.native.0rtt.{PBK}"));
        assert!(validate_xray(
            "mlkem",
            &build_xray_single(&enc, &opts).unwrap()
        ));

        // VLESS tcp http header
        let mut th = vless();
        th.tls = TlsMode::Tls;
        th.sni = Some("www.example.net".into());
        th.header_type = Some("http".into());
        th.host = Some("cdn.example.net".into());
        th.path = Some("/obfs".into());
        assert!(validate_xray(
            "tcp-http",
            &build_xray_single(&th, &opts).unwrap()
        ));

        // vmess ws tls
        let mut vm = vmess();
        vm.network = "ws".into();
        vm.tls = TlsMode::Tls;
        vm.sni = Some("vm.example.net".into());
        vm.host = Some("cdn.example.net".into());
        vm.path = Some("/ws".into());
        assert!(validate_xray(
            "vmess-ws",
            &build_xray_single(&vm, &opts).unwrap()
        ));

        // trojan tls grpc
        let mut tr = trojan();
        tr.tls = TlsMode::Tls;
        tr.sni = Some("tr.example.net".into());
        tr.network = "grpc".into();
        tr.service_name = Some("svc".into());
        assert!(validate_xray(
            "trojan-grpc",
            &build_xray_single(&tr, &opts).unwrap()
        ));

        // shadowsocks plugin
        let mut ss = shadowsocks();
        ss.plugin = Some("obfs-local".into());
        ss.plugin_opts = Some("obfs=http;obfs-host=cdn.example.net".into());
        assert!(validate_xray(
            "ss-plugin",
            &build_xray_single(&ss, &opts).unwrap()
        ));

        // socks and http tls
        let mut socks = base(Protocol::Socks);
        socks.username = Some("u".into());
        socks.password = Some("p".into());
        assert!(validate_xray(
            "socks",
            &build_xray_single(&socks, &opts).unwrap()
        ));
        let mut http = base(Protocol::Http);
        http.tls = TlsMode::Tls;
        http.sni = Some("proxy.example.net".into());
        http.username = Some("u".into());
        http.password = Some("p".into());
        assert!(validate_xray(
            "http-tls",
            &build_xray_single(&http, &opts).unwrap()
        ));
    }
}
