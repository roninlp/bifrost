//! sing-box 1.13 pool/single and Xray 26 single-profile config generation.

use crate::link::{decode_base64_bytes, normalize_cidr, normalize_network};
use crate::model::{
    CoreChoice, FragmentSettings, GrpcSettings, HappyEyeballsSettings, KcpSettings, MuxSettings,
    PolicyGroup, PolicyGroupKind, Profile, Protocol, RoutingRule, RoutingSettings, RuleType,
    Settings, TlsMode,
};
use crate::routing::{
    canonical_singbox_optional_strategy, canonical_singbox_strategy, canonical_xray_freedom_strategy,
    canonical_xray_routing_strategy, normalize_port_token, normalize_network as normalize_rule_network,
};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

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

/// Canonical log level names accepted in settings: `debug`, `info`, `warn`, `error`, `none`.
pub fn canonical_log_level(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "trace" | "debug" => "debug",
        "info" | "notice" => "info",
        "warn" | "warning" => "warn",
        "error" | "err" | "fatal" => "error",
        "none" | "off" | "silent" | "disabled" => "none",
        _ => "warn",
    }
}

/// Map a settings log level onto sing-box's `log.level` names.
pub fn singbox_log_level(raw: &str) -> &'static str {
    match canonical_log_level(raw) {
        "debug" => "debug",
        "info" => "info",
        "warn" => "warn",
        "error" => "error",
        // sing-box has no "none" level; panic keeps output effectively silent.
        _ => "panic",
    }
}

/// Map a settings log level onto Xray's `log.loglevel` names.
pub fn xray_log_level(raw: &str) -> &'static str {
    match canonical_log_level(raw) {
        "debug" => "debug",
        "info" => "info",
        "warn" => "warning",
        "error" => "error",
        _ => "none",
    }
}

fn apply_singbox_mixin(config: Value, settings: Option<&Settings>) -> Result<Value, ConfigError> {
    let Some(settings) = settings else {
        return Ok(config);
    };
    merge_template_json(config, settings.clash.mixin_json.as_deref())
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

// ---------------------------------------------------------------------------
// Tuning helpers shared by the sing-box and Xray builders

fn effective_mux<'a>(p: &'a Profile, settings: &'a Settings) -> &'a MuxSettings {
    p.transport
        .as_ref()
        .and_then(|t| t.mux.as_ref())
        .unwrap_or(&settings.mux)
}

fn effective_fragment<'a>(p: &'a Profile, settings: &'a Settings) -> &'a FragmentSettings {
    p.transport
        .as_ref()
        .and_then(|t| t.fragment.as_ref())
        .unwrap_or(&settings.fragment)
}

fn effective_kcp<'a>(p: &'a Profile, settings: &'a Settings) -> &'a KcpSettings {
    p.transport
        .as_ref()
        .and_then(|t| t.kcp.as_ref())
        .unwrap_or(&settings.kcp)
}

fn effective_grpc<'a>(p: &'a Profile, settings: &'a Settings) -> &'a GrpcSettings {
    p.transport
        .as_ref()
        .and_then(|t| t.grpc.as_ref())
        .unwrap_or(&settings.grpc)
}

fn effective_happy<'a>(p: &'a Profile, settings: &'a Settings) -> &'a HappyEyeballsSettings {
    p.transport
        .as_ref()
        .and_then(|t| t.happy_eyeballs.as_ref())
        .unwrap_or(&settings.happy_eyeballs)
}

fn effective_user_agent(p: &Profile, settings: &Settings) -> Option<String> {
    trim_opt(&p.user_agent).or_else(|| {
        let ua = settings.default_user_agent.trim();
        (!ua.is_empty()).then(|| ua.to_string())
    })
}

fn effective_fingerprint(p: &Profile, settings: &Settings, reality_default: bool) -> Option<String> {
    trim_opt(&p.fingerprint).or_else(|| {
        let fp = settings.default_fingerprint.trim();
        (!fp.is_empty()).then(|| fp.to_string())
    }).or_else(|| {
        (reality_default && p.tls == TlsMode::Reality).then(|| "chrome".to_string())
    })
}

fn valid_singbox_mux_protocol(protocol: &str) -> String {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "h2mux" => "h2mux".to_string(),
        "yamux" => "yamux".to_string(),
        _ => "smux".to_string(),
    }
}

fn split_ranges(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    if h.eq_ignore_ascii_case("localhost") {
        return true;
    }
    h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn should_bind_host(host: &str) -> bool {
    !host.trim().is_empty() && !is_loopback_host(host)
}

fn singbox_should_bind(host: &str, detour: Option<&str>) -> bool {
    detour.map(str::trim).filter(|s| !s.is_empty()).is_none() && should_bind_host(host)
}

fn fragment_mask_value(fragment: &FragmentSettings, reality: bool) -> Value {
    let lengths = split_ranges(&fragment.lengths);
    let lengths = if lengths.is_empty() {
        vec!["50-100".to_string()]
    } else {
        lengths
    };
    let delays = split_ranges(&fragment.delays);
    let delays = if delays.is_empty() {
        vec!["10-20".to_string()]
    } else {
        delays
    };
    let mut packets = fragment.packets.trim();
    if packets.is_empty() {
        packets = "tlshello";
    }
    let packets = if reality && packets.eq_ignore_ascii_case("tlshello") {
        "1-3".to_string()
    } else {
        packets.to_ascii_lowercase()
    };
    let mut max_split = fragment.max_split.trim().to_string();
    if max_split.is_empty() {
        max_split = "0".to_string();
    }
    let max_split_value = if max_split.contains('-') {
        Value::String(max_split)
    } else {
        max_split
            .parse::<u64>()
            .map(|v| json!(v))
            .unwrap_or_else(|_| Value::String("0".to_string()))
    };
    let mut settings = Map::new();
    settings.insert("packets".to_string(), Value::String(packets));
    settings.insert("lengths".to_string(), json!(lengths));
    settings.insert("delays".to_string(), json!(delays));
    settings.insert("maxSplit".to_string(), max_split_value);
    // Legacy Xray 26.x compatibility fields (single range).
    settings.insert("length".to_string(), json!(lengths[0]));
    settings.insert("delay".to_string(), json!(delays[0]));
    json!({
        "type": "fragment",
        "settings": Value::Object(settings)
    })
}

fn sniff_dest_override(settings: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    for item in &settings.sniffing.dest_override {
        let v = item.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "http" | "tls" | "quic" | "fakedns") && !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

fn singbox_sniff_rule(settings: &Settings) -> Value {
    let sniffers: Vec<String> = sniff_dest_override(settings)
        .into_iter()
        .filter(|s| matches!(s.as_str(), "http" | "tls" | "quic"))
        .collect();
    if sniffers.is_empty() {
        json!({ "action": "sniff" })
    } else {
        json!({ "action": "sniff", "sniffer": sniffers })
    }
}

// ---------------------------------------------------------------------------
// Routing helpers shared by sing-box and Xray builders

const DEFAULT_SRS_SOURCE_URL: &str = "https://github.com/SagerNet/sing-geosite/raw/rule-set/";

fn port_entries_singbox(entries: &[String]) -> (Vec<u16>, Vec<String>) {
    let mut ports: Vec<u16> = Vec::new();
    let mut ranges: Vec<String> = Vec::new();
    for raw in entries {
        for token in raw.split(|c: char| c == ',' || c == '\n' || c.is_whitespace()) {
            let Some(norm) = normalize_port_token(token) else {
                continue;
            };
            if let Some((lo, hi)) = norm.split_once('-') {
                let range = format!("{lo}:{hi}");
                if !ranges.contains(&range) {
                    ranges.push(range);
                }
            } else if let Ok(p) = norm.parse::<u16>()
                && !ports.contains(&p)
            {
                ports.push(p);
            }
        }
    }
    (ports, ranges)
}

fn port_entries_xray(entries: &[String]) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in entries {
        for token in raw.split(|c: char| c == ',' || c == '\n' || c.is_whitespace()) {
            if let Some(norm) = normalize_port_token(token)
                && !out.contains(&norm)
            {
                out.push(norm);
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join(","))
    }
}

fn network_entries(text: &str) -> Vec<String> {
    let normalized = normalize_rule_network(text);
    normalized
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn sanitize_ruleset_tag(tag: &str) -> String {
    let mut out = String::new();
    for ch in tag.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn srs_rule_set_url(routing: &RoutingSettings, kind: &str, name: &str) -> String {
    let default_base = if kind == "geoip" {
        "https://github.com/SagerNet/sing-geoip/raw/rule-set/"
    } else {
        DEFAULT_SRS_SOURCE_URL
    };
    let base = {
        let b = routing.srs_source_url.trim();
        if b.is_empty() { default_base } else { b }
    };
    let base = base.trim_end_matches('/');
    let base = if kind == "geoip" && base.contains("sing-geosite") {
        base.replace("sing-geosite", "sing-geoip")
    } else {
        base.to_string()
    };
    format!("{base}/{kind}-{name}.srs")
}

#[derive(Default)]
struct SingboxRuleSets {
    /// (tag, kind, name) for remote geosite/geoip rule sets.
    entries: Vec<(String, String, String)>,
    custom_tags: Vec<String>,
}

impl SingboxRuleSets {
    fn add_remote(&mut self, kind: &str, raw_name: &str) -> String {
        let name = raw_name.trim().to_ascii_lowercase();
        let name = name
            .strip_prefix("geosite:")
            .or_else(|| name.strip_prefix("geoip:"))
            .unwrap_or(&name)
            .to_string();
        // Allow explicit references to local custom rule sets: custom:<tag>.
        for prefix in ["custom:", "rs:", "ruleset:"] {
            if let Some(tag) = name.strip_prefix(prefix) {
                let tag = sanitize_ruleset_tag(tag);
                if !tag.is_empty() && !self.custom_tags.contains(&tag) {
                    self.custom_tags.push(tag.clone());
                }
                return tag;
            }
        }
        let tag = format!("{kind}-{}", sanitize_ruleset_tag(&name));
        if !self.entries.iter().any(|(t, _, _)| t == &tag) {
            self.entries.push((tag.clone(), kind.to_string(), name));
        }
        tag
    }

    fn into_json(self, routing: &RoutingSettings) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        for (tag, kind, name) in self.entries {
            let url = srs_rule_set_url(routing, &kind, &name);
            out.push(json!({
                "type": "remote",
                "tag": tag,
                "format": "binary",
                "url": url
            }));
        }
        let path = routing.custom_ruleset_path_singbox.trim();
        if !path.is_empty() {
            let p = std::path::Path::new(path);
            let mut add_local = |tag: String, file: &std::path::Path| {
                if out.iter().any(|v| v["tag"] == tag.as_str()) {
                    return;
                }
                let format = if file
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                {
                    "source"
                } else {
                    "binary"
                };
                out.push(json!({
                    "type": "local",
                    "tag": tag,
                    "format": format,
                    "path": file.to_string_lossy()
                }));
            };
            if p.is_file() {
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(sanitize_ruleset_tag)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "custom".to_string());
                let tag = if stem.starts_with("custom-") { stem } else { format!("custom-{stem}") };
                add_local(tag, p);
            } else if p.is_dir()
                && let Ok(rd) = std::fs::read_dir(p)
            {
                let mut files: Vec<std::path::PathBuf> =
                    rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
                files.sort();
                for file in files {
                    if !file.is_file() {
                        continue;
                    }
                    let ext = file
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if ext != "srs" && ext != "json" {
                        continue;
                    }
                    let stem = file
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(sanitize_ruleset_tag)
                        .unwrap_or_default();
                    if stem.is_empty() {
                        continue;
                    }
                    let tag = if stem.starts_with("custom-") { stem } else { format!("custom-{stem}") };
                    add_local(tag, &file);
                }
            }
        }
        out
    }
}

fn apply_singbox_rule_fields(rule: &RoutingRule, matcher: &mut Map<String, Value>, sets: &mut SingboxRuleSets) {
    if !rule.domain_full.is_empty() {
        matcher.insert("domain".to_string(), json!(rule.domain_full));
    }
    if !rule.domain_suffix.is_empty() {
        matcher.insert("domain_suffix".to_string(), json!(rule.domain_suffix));
    }
    if !rule.domain_keyword.is_empty() {
        matcher.insert("domain_keyword".to_string(), json!(rule.domain_keyword));
    }
    if !rule.domain_regex.is_empty() {
        matcher.insert("domain_regex".to_string(), json!(rule.domain_regex));
    }
    let mut rule_set_tags: Vec<String> = Vec::new();
    for name in &rule.geosite {
        let tag = sets.add_remote("geosite", name);
        if !tag.is_empty() && !rule_set_tags.contains(&tag) {
            rule_set_tags.push(tag);
        }
    }
    for name in &rule.geoip {
        let tag = sets.add_remote("geoip", name);
        if !tag.is_empty() && !rule_set_tags.contains(&tag) {
            rule_set_tags.push(tag);
        }
    }
    if !rule_set_tags.is_empty() {
        matcher.insert("rule_set".to_string(), json!(rule_set_tags));
    }
    if !rule.ip_cidr.is_empty() {
        matcher.insert("ip_cidr".to_string(), json!(rule.ip_cidr));
    }
    if !rule.ip_ext.is_empty() {
        // Xray `ext:` geo files are not usable by sing-box; keep plain CIDR/IP
        // entries and leave `ext:` entries to the Xray emitter.
        let mut cidrs: Vec<String> = Vec::new();
        for raw in &rule.ip_ext {
            let looks_ip = raw.parse::<std::net::IpAddr>().is_ok()
                || raw.contains('/')
                    && raw
                        .split('/')
                        .next()
                        .is_some_and(|a| a.parse::<std::net::IpAddr>().is_ok());
            if looks_ip && !cidrs.contains(raw) {
                cidrs.push(raw.clone());
            }
        }
        if !cidrs.is_empty() {
            matcher.insert("ip_cidr".to_string(), json!(cidrs));
        }
    }
    let (ports, port_ranges) = port_entries_singbox(&rule.ports);
    if !ports.is_empty() {
        matcher.insert("port".to_string(), json!(ports));
    }
    if !port_ranges.is_empty() {
        matcher.insert("port_range".to_string(), json!(port_ranges));
    }
    let (src_ports, src_ranges) = port_entries_singbox(&rule.source_ports);
    if !src_ports.is_empty() {
        matcher.insert("source_port".to_string(), json!(src_ports));
    }
    if !src_ranges.is_empty() {
        matcher.insert("source_port_range".to_string(), json!(src_ranges));
    }
    let network = network_entries(&rule.network);
    if !network.is_empty() {
        matcher.insert("network".to_string(), json!(network));
    }
    if !rule.protocol.is_empty() {
        matcher.insert("protocol".to_string(), json!(rule.protocol));
    }
    if !rule.inbound_tags.is_empty() {
        matcher.insert("inbound".to_string(), json!(rule.inbound_tags));
    }
    if !rule.process_name.is_empty() {
        matcher.insert("process_name".to_string(), json!(rule.process_name));
    }
    if !rule.source_ip.is_empty() {
        matcher.insert("source_ip_cidr".to_string(), json!(rule.source_ip));
    }
}

fn resolve_singbox_target(
    target: &str,
    profile_refs: &HashMap<String, String>,
    group_refs: &HashMap<String, String>,
) -> String {
    let lower = target.trim().to_ascii_lowercase();
    match lower.as_str() {
        "" | "proxy" => "proxy".to_string(),
        "direct" => "direct".to_string(),
        "block" | "reject" => "block".to_string(),
        other => {
            if let Some(tag) = profile_refs.get(other) {
                tag.clone()
            } else if let Some(tag) = group_refs.get(other) {
                tag.clone()
            } else {
                "proxy".to_string()
            }
        }
    }
}

fn build_singbox_rule(
    r: &RoutingRule,
    profile_refs: &HashMap<String, String>,
    group_refs: &HashMap<String, String>,
    sets: &mut SingboxRuleSets,
) -> Option<Value> {
    if !r.enabled || r.rule_type == RuleType::Dns {
        return None;
    }
    let mut matcher = Map::new();
    apply_singbox_rule_fields(r, &mut matcher, sets);
    let target = resolve_singbox_target(&r.outbound, profile_refs, group_refs);
    if target == "block" {
        matcher.insert("action".to_string(), Value::String("reject".to_string()));
    } else {
        matcher.insert("outbound".to_string(), Value::String(target));
    }
    if matcher.is_empty() || (matcher.len() == 1 && matcher.contains_key("outbound")) {
        // A rule with no conditions behaves as a catch-all; keep it only if
        // it actually has an outbound/action (it does at this point).
    }
    Some(Value::Object(matcher))
}

fn singbox_route_strategy(settings: &Settings) -> Option<String> {
    if !settings.ipv6_enabled || (settings.dns.enabled && settings.dns.block_aaaa) {
        return Some("ipv4_only".to_string());
    }
    if settings.dns.enabled {
        let strategy = crate::dns::singbox_strategy_for_dns(&settings.dns.strategy_proxy);
        if !strategy.is_empty() {
            return Some(strategy);
        }
    }
    let s = settings.routing.routing_domain_strategy_singbox.trim();
    if s.is_empty() {
        None
    } else {
        Some(canonical_singbox_strategy(s))
    }
}

fn ensure_singbox_local_dns(root: &mut Map<String, Value>) {
    let dns = root
        .entry("dns".to_string())
        .or_insert_with(|| json!({ "servers": [] }));
    if let Some(obj) = dns.as_object_mut() {
        let servers = obj
            .entry("servers".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = servers.as_array_mut() {
            let has_local = arr
                .iter()
                .any(|s| s.get("tag").and_then(Value::as_str) == Some("local"));
            if !has_local {
                arr.insert(0, json!({ "type": "local", "tag": "local" }));
            }
        }
    }
}

fn apply_singbox_route(
    root: &mut Map<String, Value>,
    rules: Vec<Value>,
    settings: Option<&Settings>,
    final_tag: String,
    rule_sets: Vec<Value>,
) {
    let mut route = Map::new();
    route.insert("rules".to_string(), Value::Array(rules));
    route.insert("final".to_string(), Value::String(final_tag));
    if !rule_sets.is_empty() {
        route.insert("rule_set".to_string(), Value::Array(rule_sets));
    }
    if let Some(settings) = settings
        && let Some(strategy) = singbox_route_strategy(settings)
    {
        ensure_singbox_local_dns(root);
        route.insert(
            "default_domain_resolver".to_string(),
            json!({ "server": "local", "strategy": strategy }),
        );
    }
    if let Some(settings) = settings
        && settings.tun.native_singbox()
        && crate::tun::wants_hijack_dns(&settings.tun)
    {
        ensure_singbox_local_dns(root);
    }
    root.insert("route".to_string(), Value::Object(route));
}

fn singbox_inbounds(
    settings: Option<&Settings>,
    mixed_port: u16,
) -> Result<Vec<Value>, ConfigError> {
    let mut out = vec![singbox_base_inbound("socks", "127.0.0.1", mixed_port)];
    if let Some(settings) = settings {
        let r = &settings.routing;
        if r.second_port > 0 && r.second_port != mixed_port {
            out.push(singbox_base_inbound("socks2", "127.0.0.1", r.second_port));
        }
        if r.lan_port > 0 && r.lan_port != mixed_port && r.lan_port != r.second_port {
            out.push(singbox_base_inbound("socks3", "0.0.0.0", r.lan_port));
        }
        if settings.tun.native_singbox() {
            let tun = crate::tun::singbox_tun_inbound(&settings.tun, Some(mixed_port))
                .map_err(ConfigError::InvalidValue)?;
            out.push(tun);
        }
    }
    Ok(out)
}

/// Route rules contributed by the TUN integration (hijack-dns and ICMP policy).
fn singbox_tun_rules(tun: &crate::model::TunSettings) -> Vec<Value> {
    if !tun.enabled {
        return Vec::new();
    }
    let mut rules = Vec::new();
    if tun.native_singbox() && crate::tun::wants_hijack_dns(tun) {
        rules.push(json!({ "protocol": ["dns"], "action": "hijack-dns" }));
    }
    let icmp = crate::tun::canonical_icmp_policy(&tun.icmp_policy);
    match icmp.as_str() {
        "direct" => rules.push(json!({ "protocol": ["icmp"], "outbound": "direct" })),
        "proxy" => rules.push(json!({ "protocol": ["icmp"], "outbound": "proxy" })),
        "block" => rules.push(json!({ "protocol": ["icmp"], "action": "reject" })),
        _ => {}
    }
    rules
}

fn apply_singbox_wireguard_dns(
    root: &mut Map<String, Value>,
    profile: &Profile,
    settings: Option<&Settings>,
) {
    if profile.protocol != Protocol::WireGuard {
        return;
    }
    let mut servers: Vec<Value> = Vec::new();
    let mut first_tag: Option<String> = None;
    for (idx, raw) in profile.dns.iter().enumerate() {
        let dns = raw.trim();
        if dns.is_empty() {
            continue;
        }
        let lower = dns.to_ascii_lowercase();
        let is_http = lower.starts_with("https://") || lower.starts_with("http://");
        let tag = format!("wg-dns-{}", idx + 1);
        let server = if is_http {
            json!({
                "type": "https",
                "tag": tag,
                "server": dns,
                "detour": "proxy"
            })
        } else {
            json!({
                "type": "udp",
                "tag": tag,
                "server": dns,
                "detour": "proxy"
            })
        };
        if first_tag.is_none() {
            first_tag = Some(tag);
        }
        servers.push(server);
    }
    let Some(first_tag) = first_tag else {
        return;
    };
    // Keep any existing local server (emitted for IPv4-only resolution) and append WG DNS.
    let dns = root
        .entry("dns".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(obj) = dns.as_object_mut() {
        let list = obj
            .entry("servers".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = list.as_array_mut() {
            arr.extend(servers);
        }
    }
    let ipv6_enabled = settings.map(|s| s.ipv6_enabled).unwrap_or(true);
    let resolver = if ipv6_enabled {
        match settings.and_then(singbox_route_strategy) {
            Some(strategy) => json!({ "server": first_tag, "strategy": strategy }),
            None => json!(first_tag),
        }
    } else {
        json!({ "server": first_tag, "strategy": "ipv4_only" })
    };
    let route = root
        .entry("route".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(obj) = route.as_object_mut() {
        obj.insert("default_domain_resolver".to_string(), resolver);
    }
}

fn apply_singbox_experimental_cache(
    root: &mut Map<String, Value>,
    settings: Option<&Settings>,
) {
    if let Some(settings) = settings
        && settings.cache_file_enabled
    {
        let experimental = root
            .entry("experimental".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(map) = experimental.as_object_mut() {
            map.insert(
                "cache_file".to_string(),
                json!({ "enabled": true }),
            );
        }
    }
}

fn apply_singbox_dial(
    map: &mut Map<String, Value>,
    p: &Profile,
    detour: Option<&str>,
    settings: Option<&Settings>,
) {
    let Some(settings) = settings else {
        return;
    };
    if settings.dns.enabled {
        let strategy = crate::dns::singbox_strategy_for_dns(&settings.dns.strategy_proxy_dial);
        if !strategy.is_empty() {
            map.insert(
                "domain_resolver".to_string(),
                json!({ "server": "local", "strategy": strategy }),
            );
        }
    }
    if !singbox_should_bind(&p.address, detour) {
        return;
    }
    let bind_interface = settings.bind_interface.trim();
    if !bind_interface.is_empty() {
        map.insert(
            "bind_interface".to_string(),
            Value::String(bind_interface.to_string()),
        );
    }
    let send_through = settings.send_through.trim();
    if !send_through.is_empty()
        && send_through.parse::<std::net::Ipv4Addr>().is_ok()
    {
        map.insert(
            "inet4_bind_address".to_string(),
            Value::String(send_through.to_string()),
        );
    }
    // sing-box 1.13 network_strategy conflicts with explicit bind options.
    if bind_interface.is_empty() && send_through.is_empty() {
        let happy = effective_happy(p, settings);
        if happy.enabled {
            map.insert(
                "network_strategy".to_string(),
                Value::String("hybrid".to_string()),
            );
            map.insert(
                "fallback_delay".to_string(),
                Value::String(format!("{}ms", happy.try_delay_ms)),
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DnsTargetKind {
    Direct,
    Remote,
    Block,
}

fn dns_target_kind(outbound: &str) -> DnsTargetKind {
    let o = outbound.trim();
    if o.eq_ignore_ascii_case("direct") {
        DnsTargetKind::Direct
    } else if o.eq_ignore_ascii_case("block") || o.eq_ignore_ascii_case("reject") {
        DnsTargetKind::Block
    } else {
        DnsTargetKind::Remote
    }
}

fn singbox_dns_domain_matcher(
    rule: &RoutingRule,
    sets: &mut SingboxRuleSets,
) -> Map<String, Value> {
    let mut matcher = Map::new();
    if !rule.domain_full.is_empty() {
        matcher.insert("domain".to_string(), json!(rule.domain_full));
    }
    if !rule.domain_suffix.is_empty() {
        matcher.insert("domain_suffix".to_string(), json!(rule.domain_suffix));
    }
    if !rule.domain_keyword.is_empty() {
        matcher.insert("domain_keyword".to_string(), json!(rule.domain_keyword));
    }
    if !rule.domain_regex.is_empty() {
        matcher.insert("domain_regex".to_string(), json!(rule.domain_regex));
    }
    let mut rule_set_tags: Vec<String> = Vec::new();
    for name in &rule.geosite {
        let tag = sets.add_remote("geosite", name);
        if !tag.is_empty() && !rule_set_tags.contains(&tag) {
            rule_set_tags.push(tag);
        }
    }
    if !rule_set_tags.is_empty() {
        matcher.insert("rule_set".to_string(), json!(rule_set_tags));
    }
    matcher
}

fn append_singbox_dns_routing_rule(
    rule: &RoutingRule,
    rules: &mut Vec<Value>,
    settings: &Settings,
    direct_tag: &str,
    remote_tag: &str,
    sets: &mut SingboxRuleSets,
) {
    if !rule.enabled || !matches!(rule.rule_type, RuleType::Dns | RuleType::All) {
        return;
    }
    let mut matcher = singbox_dns_domain_matcher(rule, sets);
    if matcher.is_empty() {
        return;
    }
    match dns_target_kind(&rule.outbound) {
        DnsTargetKind::Block => {
            matcher.insert("action".to_string(), Value::String("predefined".to_string()));
            matcher.insert("rcode".to_string(), Value::String("NXDOMAIN".to_string()));
            rules.push(Value::Object(matcher));
        }
        DnsTargetKind::Direct => {
            let dns = &settings.dns;
            let expected = crate::dns::parse_expected_ips(&dns.direct_expected_ips);
            let matching_regions: Vec<String> = expected
                .regions
                .iter()
                .filter(|region| {
                    rule.geosite
                        .iter()
                        .any(|g| crate::dns::geosite_matches_region(g, region))
                })
                .cloned()
                .collect();
            let apply_expected = if !expected.regions.is_empty() {
                !matching_regions.is_empty()
            } else {
                !expected.cidrs.is_empty()
            };
            if apply_expected {
                // In sing-box 1.13 a DNS rule can carry response IP matchers; an
                // answer that misses them is rejected and evaluation continues to
                // the fallback rule below.
                let mut added = 0usize;
                if !expected.cidrs.is_empty() {
                    let mut r = matcher.clone();
                    r.insert("ip_cidr".to_string(), json!(expected.cidrs));
                    r.insert("server".to_string(), Value::String(direct_tag.to_string()));
                    rules.push(Value::Object(r));
                    added += 1;
                }
                for region in &matching_regions {
                    let tag = sets.add_remote("geoip", region);
                    if tag.is_empty() {
                        continue;
                    }
                    let mut r = matcher.clone();
                    let mut tags: Vec<String> = r
                        .get("rule_set")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                    r.insert("rule_set".to_string(), json!(tags));
                    r.insert("server".to_string(), Value::String(direct_tag.to_string()));
                    rules.push(Value::Object(r));
                    added += 1;
                }
                if added == 0 {
                    let mut r = matcher.clone();
                    r.insert("server".to_string(), Value::String(direct_tag.to_string()));
                    rules.push(Value::Object(r));
                }
                let mut fallback = matcher;
                fallback.insert("server".to_string(), Value::String(remote_tag.to_string()));
                rules.push(Value::Object(fallback));
            } else {
                matcher.insert("server".to_string(), Value::String(direct_tag.to_string()));
                rules.push(Value::Object(matcher));
            }
        }
        DnsTargetKind::Remote => {
            let fakeip_server = settings.dns.fakeip_enabled && !settings.dns.fakeip_global;
            let mut r = matcher;
            if fakeip_server {
                r.insert("query_type".to_string(), json!([1, 28]));
                r.insert("server".to_string(), Value::String("fakeip".to_string()));
                r.insert("rewrite_ttl".to_string(), json!(1));
            } else {
                r.insert("server".to_string(), Value::String(remote_tag.to_string()));
            }
            rules.push(Value::Object(r));
        }
    }
}

fn singbox_dns_server_host(addr: &str) -> Option<String> {
    let a = addr.trim();
    if a.is_empty() {
        return None;
    }
    if a.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let lower = a.to_ascii_lowercase();
    if lower == "local" || lower == "localhost" || lower.starts_with("dhcp") {
        return None;
    }
    if a.contains("://") {
        let parsed = url::Url::parse(a).ok()?;
        let host = parsed.host_str()?.trim().trim_start_matches('[').trim_end_matches(']');
        if host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok() {
            return None;
        }
        return Some(host.to_ascii_lowercase());
    }
    // Bare host, host:port or IPv6.
    let (host, _) = split_host_port(a);
    if host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok()
    {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

fn split_host_port(authority: &str) -> (String, Option<u16>) {
    let a = authority.trim();
    if a.is_empty() {
        return (String::new(), None);
    }
    if let Ok(ip) = a.parse::<std::net::IpAddr>() {
        return (ip.to_string(), None);
    }
    if a.starts_with('[') {
        if let Some(end) = a.find(']') {
            let host = a[1..end].to_string();
            let rest = a[end + 1..].trim_start_matches(':');
            let port = rest.parse::<u16>().ok();
            return (host, port);
        }
    }
    if a.matches(':').count() == 1
        && let Some((host, port)) = a.split_once(':')
    {
        if let Ok(p) = port.trim().parse::<u16>() {
            return (host.trim().to_string(), Some(p));
        }
        return (a.to_string(), None);
    }
    (a.to_string(), None)
}

fn parse_singbox_dns_server(
    addr: &str,
    tag: &str,
    detour: Option<&str>,
    domain_resolver: Option<&str>,
) -> Value {
    let a = addr.trim();
    let mut m = Map::new();
    m.insert("tag".to_string(), Value::String(tag.to_string()));
    let lower = a.to_ascii_lowercase();
    if lower == "local" || lower == "localhost" {
        m.insert("type".to_string(), Value::String("local".to_string()));
    } else if lower == "dhcp" || lower.starts_with("dhcp://") {
        m.insert("type".to_string(), Value::String("dhcp".to_string()));
        if let Some(rest) = a.strip_prefix("dhcp://") {
            let host = rest.trim().trim_end_matches('/');
            if !host.is_empty() && !host.eq_ignore_ascii_case("auto") {
                m.insert("server".to_string(), Value::String(host.to_string()));
            }
        }
    } else {
        let mut ty = "udp".to_string();
        let mut host = a.to_string();
        let mut port: Option<u16> = None;
        let mut path: Option<String> = None;
        let mut force_direct = false;
        if a.parse::<std::net::IpAddr>().is_ok() {
            // bare IP
        } else if a.contains("://") {
            if let Ok(parsed) = url::Url::parse(a) {
                let mut scheme = parsed.scheme().to_ascii_lowercase();
                if let Some(stripped) = scheme.strip_suffix("+local") {
                    force_direct = true;
                    scheme = stripped.to_string();
                }
                ty = match scheme.as_str() {
                    "tcp" | "tls" | "quic" | "https" | "h3" | "udp" => scheme,
                    _ => "udp".to_string(),
                };
                host = parsed
                    .host_str()
                    .unwrap_or("")
                    .trim_matches(['[', ']'])
                    .to_string();
                port = parsed.port();
                let p = parsed.path();
                if !p.is_empty() && p != "/" {
                    path = Some(p.to_string());
                }
            }
        } else {
            let (h, p) = split_host_port(a);
            host = h;
            port = p;
        }
        m.insert("type".to_string(), Value::String(ty.clone()));
        if !host.is_empty() {
            m.insert("server".to_string(), Value::String(host));
        }
        if let Some(p) = port {
            m.insert("server_port".to_string(), json!(p));
        }
        if matches!(ty.as_str(), "https" | "h3")
            && let Some(p) = path
        {
            m.insert("path".to_string(), Value::String(p));
        }
        if force_direct {
            m.insert("detour".to_string(), Value::String("direct".to_string()));
        }
    }
    if let Some(d) = detour
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !m.contains_key("detour")
    {
        m.insert("detour".to_string(), Value::String(d.to_string()));
    }
    if let Some(dr) = domain_resolver {
        m.insert(
            "domain_resolver".to_string(),
            Value::String(dr.to_string()),
        );
    }
    Value::Object(m)
}

fn build_singbox_dns(
    settings: &Settings,
    sets: &mut SingboxRuleSets,
) -> Result<Value, ConfigError> {
    let dns = &settings.dns;
    let raw = dns.singbox_dns_json.trim();
    if !raw.is_empty() {
        let value: Value = serde_json::from_str(raw).map_err(|e| {
            ConfigError::InvalidValue(format!("invalid sing-box DNS JSON: {e}"))
        })?;
        if !value.is_object() {
            return Err(ConfigError::InvalidValue(
                "sing-box DNS JSON must be an object".to_string(),
            ));
        }
        return Ok(value);
    }
    let direct_addrs =
        crate::dns::split_dns_addresses(&dns.direct_dns, crate::dns::DEFAULT_DIRECT_DNS);
    let remote_addrs =
        crate::dns::split_dns_addresses(&dns.remote_dns, crate::dns::DEFAULT_REMOTE_DNS);
    let bootstrap_addrs = crate::dns::split_dns_addresses(
        &dns.bootstrap_dns,
        crate::dns::DEFAULT_BOOTSTRAP_DNS,
    );
    let hosts = crate::dns::effective_hosts(dns);
    let hosts_obj: Value = Value::Object(
        hosts
            .iter()
            .map(|(h, ips)| (h.clone(), json!(ips)))
            .collect(),
    );

    let mut servers: Vec<Value> = Vec::new();
    let local_addr = bootstrap_addrs.first().map(String::as_str).unwrap_or(crate::dns::DEFAULT_BOOTSTRAP_DNS);
    let local_tag = "local";
    servers.push(parse_singbox_dns_server(local_addr, local_tag, None, None));

    let resolver_for = |addr: &str| -> Option<String> {
        let host = singbox_dns_server_host(addr)?;
        if hosts.contains_key(&host) {
            Some("hosts".to_string())
        } else {
            Some("local".to_string())
        }
    };

    let mut direct_tags: Vec<String> = Vec::new();
    let mut remote_tags: Vec<String> = Vec::new();
    for (i, addr) in remote_addrs.iter().enumerate() {
        let tag = if i == 0 {
            "remote-dns".to_string()
        } else {
            format!("remote-dns-{}", i + 1)
        };
        let dr = resolver_for(addr);
        servers.push(parse_singbox_dns_server(
            addr,
            &tag,
            Some("proxy"),
            dr.as_deref(),
        ));
        remote_tags.push(tag);
    }
    for (i, addr) in direct_addrs.iter().enumerate() {
        let tag = if i == 0 {
            "direct-dns".to_string()
        } else {
            format!("direct-dns-{}", i + 1)
        };
        let dr = resolver_for(addr);
        servers.push(parse_singbox_dns_server(
            addr,
            &tag,
            None,
            dr.as_deref(),
        ));
        direct_tags.push(tag);
    }
    if !hosts.is_empty() {
        servers.push(json!({
            "type": "hosts",
            "tag": "hosts",
            "predefined": hosts_obj,
        }));
    }
    if dns.fakeip_enabled {
        let mut fake = Map::new();
        fake.insert("type".to_string(), Value::String("fakeip".to_string()));
        fake.insert("tag".to_string(), Value::String("fakeip".to_string()));
        fake.insert(
            "inet4_range".to_string(),
            Value::String(dns.fakeip_ipv4_range.clone()),
        );
        if dns.fakeip_ipv6_enabled && !dns.block_aaaa {
            fake.insert(
                "inet6_range".to_string(),
                Value::String(dns.fakeip_ipv6_range.clone()),
            );
        }
        servers.push(Value::Object(fake));
    }

    let direct_tag = direct_tags.first().cloned().unwrap_or_else(|| "direct-dns".to_string());
    let remote_tag = remote_tags.first().cloned().unwrap_or_else(|| "remote-dns".to_string());

    let mut rules: Vec<Value> = Vec::new();
    if !hosts.is_empty() {
        rules.push(json!({
            "domain": hosts.keys().cloned().collect::<Vec<_>>(),
            "server": "hosts",
        }));
    }
    if dns.block_binding_query || dns.block_svcb_https {
        let query_types = if dns.block_binding_query { vec![64, 65] } else { vec![64, 65] };
        rules.push(json!({
            "query_type": query_types,
            "action": "predefined",
            "rcode": "NOERROR",
        }));
    }
    if dns.block_aaaa {
        rules.push(json!({
            "query_type": [28],
            "action": "predefined",
            "rcode": "NOERROR",
        }));
    }
    if dns.fakeip_enabled && dns.fakeip_global {
        let mut filter_suffixes: Vec<String> = vec![
            "local".into(),
            "localhost".into(),
            "localdomain".into(),
            "home.arpa".into(),
            "invalid".into(),
            "lan".into(),
        ];
        for token in dns.fakeip_filter.split(|c: char| c == ',' || c == '\n' || c == '\r') {
            let t = token.trim().trim_start_matches("domain:").trim_start_matches('.');
            if !t.is_empty() && !filter_suffixes.iter().any(|s| s == t) {
                filter_suffixes.push(t.to_string());
            }
        }
        let fake_query = if dns.block_aaaa {
            json!([1])
        } else {
            json!([1, 28])
        };
        rules.push(json!({
            "type": "logical",
            "mode": "and",
            "rules": [
                { "query_type": fake_query },
                {
                    "invert": true,
                    "domain_suffix": filter_suffixes,
                    "domain_keyword": ["ntp", "stun"]
                }
            ],
            "server": "fakeip",
            "rewrite_ttl": 1
        }));
    }
    for rule in &settings.routing.rules {
        append_singbox_dns_routing_rule(
            rule,
            &mut rules,
            settings,
            &direct_tag,
            &remote_tag,
            sets,
        );
    }
    let use_direct_dns = settings
        .routing
        .default_outbound
        .trim()
        .eq_ignore_ascii_case("direct");
    if dns.fakeip_enabled && !dns.fakeip_global && !use_direct_dns {
        let fake_query = if dns.block_aaaa {
            json!([1])
        } else {
            json!([1, 28])
        };
        rules.push(json!({
            "query_type": fake_query,
            "server": "fakeip",
            "rewrite_ttl": 1
        }));
    }

    let mut obj = Map::new();
    obj.insert("servers".to_string(), Value::Array(servers));
    if !rules.is_empty() {
        obj.insert("rules".to_string(), Value::Array(rules));
    }
    obj.insert(
        "final".to_string(),
        Value::String(if use_direct_dns {
            direct_tag
        } else {
            remote_tag
        }),
    );
    if dns.block_aaaa || !settings.ipv6_enabled {
        obj.insert("strategy".to_string(), Value::String("ipv4_only".to_string()));
    } else {
        let strategy = crate::dns::singbox_strategy_for_dns(&dns.strategy_freedom);
        if !strategy.is_empty() {
            obj.insert("strategy".to_string(), Value::String(strategy));
        }
    }
    Ok(Value::Object(obj))
}

/// Default sing-box `dns` object rendered as pretty JSON (for the advanced
/// editor's "import default DNS config" action).
pub fn default_singbox_dns_json(settings: &Settings) -> String {
    let mut s = settings.clone();
    s.dns.enabled = true;
    s.dns.singbox_dns_json.clear();
    let mut sets = SingboxRuleSets::default();
    let value = build_singbox_dns(&s, &mut sets).unwrap_or_else(|_| json!({ "servers": [] }));
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string())
}

/// Default Xray `dns` object rendered as pretty JSON (for the advanced
/// editor's "import default DNS config" action).
pub fn default_xray_dns_json(settings: &Settings) -> String {
    let mut s = settings.clone();
    s.dns.enabled = true;
    s.dns.xray_dns_json.clear();
    match build_xray_dns(&s, &HashMap::new(), &HashMap::new()) {
        Ok(Some(built)) => serde_json::to_string_pretty(&built.dns).unwrap_or_else(|_| "{}".to_string()),
        _ => serde_json::to_string_pretty(&json!({ "servers": [] })).unwrap_or_else(|_| "{}".to_string()),
    }
}

fn xray_dns_address_entry(
    addr: &str,
    domains: Option<&[String]>,
    expected_ips: Option<&[String]>,
    tag: Option<&str>,
    skip_fallback: bool,
    final_query: bool,
) -> Value {
    let a = addr.trim();
    let lower = a.to_ascii_lowercase();
    let mut m = Map::new();
    if lower == "dhcp" || lower.starts_with("dhcp://") || lower == "local" || lower == "localhost" {
        m.insert("address".to_string(), Value::String("localhost".to_string()));
    } else if a.parse::<std::net::IpAddr>().is_ok() {
        m.insert("address".to_string(), Value::String(a.to_string()));
    } else if let Some((scheme, rest)) = a.split_once("://") {
        let scheme_l = scheme.to_ascii_lowercase();
        if scheme_l.starts_with("udp") || scheme_l.is_empty() {
            let (host, port) = split_host_port(rest);
            m.insert("address".to_string(), Value::String(host));
            if let Some(p) = port {
                m.insert("port".to_string(), json!(p));
            }
        } else if scheme_l.starts_with("tcp") {
            let (host, port) = split_host_port(rest);
            m.insert(
                "address".to_string(),
                Value::String(format!("{scheme}://{host}")),
            );
            if let Some(p) = port {
                m.insert("port".to_string(), json!(p));
            }
        } else {
            m.insert("address".to_string(), Value::String(a.to_string()));
        }
    } else if !a.contains('[') && a.matches(':').count() == 1 {
        let (host, port) = split_host_port(a);
        m.insert("address".to_string(), Value::String(host));
        if let Some(p) = port {
            m.insert("port".to_string(), json!(p));
        }
    } else {
        m.insert("address".to_string(), Value::String(a.to_string()));
    }
    if let Some(d) = domains.filter(|d| !d.is_empty()) {
        m.insert("domains".to_string(), json!(d));
    }
    if let Some(e) = expected_ips.filter(|e| !e.is_empty()) {
        m.insert("expectedIPs".to_string(), json!(e));
    }
    if let Some(t) = tag {
        m.insert("tag".to_string(), Value::String(t.to_string()));
    }
    if skip_fallback {
        m.insert("skipFallback".to_string(), Value::Bool(true));
    }
    if final_query {
        m.insert("finalQuery".to_string(), Value::Bool(true));
    }
    if m.len() == 1 && m.contains_key("address") {
        // Keep bare fallback addresses compact and identical to the old style.
        if let Some(Value::String(addr)) = m.get("address") {
            return Value::String(addr.clone());
        }
    }
    Value::Object(m)
}

fn xray_rule_domains(rule: &RoutingRule) -> Vec<String> {
    let mut out = Vec::new();
    for d in &rule.domain_full {
        out.push(format!("full:{d}"));
    }
    for d in &rule.domain_suffix {
        out.push(format!("domain:{d}"));
    }
    for d in &rule.domain_keyword {
        out.push(format!("keyword:{d}"));
    }
    for d in &rule.domain_regex {
        out.push(format!("regexp:{d}"));
    }
    for d in &rule.geosite {
        let name = d.trim();
        if !name.is_empty() {
            out.push(if name.starts_with("geosite:") {
                name.to_string()
            } else {
                format!("geosite:{name}")
            });
        }
    }
    out
}

struct XrayDnsBuild {
    dns: Value,
    fakedns: Option<Value>,
    routing_rules: Vec<Value>,
    needs_direct: bool,
    needs_block: bool,
}

fn build_xray_dns(
    settings: &Settings,
    outbound_refs: &HashMap<String, String>,
    group_refs: &HashMap<String, String>,
) -> Result<Option<XrayDnsBuild>, ConfigError> {
    let dns = &settings.dns;
    if !dns.enabled {
        return Ok(None);
    }
    let mut needs_direct = false;
    let mut needs_block = false;
    let mut routing_rules: Vec<Value> = Vec::new();

    // ---- Raw / custom Xray DNS object ------------------------------------
    let raw_obj: Option<Map<String, Value>> = if dns.xray_dns_json.trim().is_empty() {
        None
    } else {
        let value: Value = serde_json::from_str(dns.xray_dns_json.trim()).map_err(|e| {
            ConfigError::InvalidValue(format!("invalid Xray DNS JSON: {e}"))
        })?;
        let mut obj = value.as_object().cloned().ok_or_else(|| {
            ConfigError::InvalidValue("Xray DNS JSON must be an object".to_string())
        })?;
        if !obj.contains_key("tag") {
            obj.insert(
                "tag".to_string(),
                Value::String("dns-module".to_string()),
            );
        }
        Some(obj)
    };

    let fakedns = if dns.fakeip_enabled {
        let ipv4 = json!({
            "ipPool": dns.fakeip_ipv4_range,
            "poolSize": crate::dns::fakeip_pool_size(&dns.fakeip_ipv4_range),
        });
        if dns.fakeip_ipv6_enabled && !dns.block_aaaa {
            let ipv6 = json!({
                "ipPool": dns.fakeip_ipv6_range,
                "poolSize": crate::dns::fakeip_pool_size(&dns.fakeip_ipv6_range),
            });
            Some(json!([ipv4, ipv6]))
        } else {
            Some(ipv4)
        }
    } else {
        None
    };

    let (dns_value, tag) = if let Some(mut raw) = raw_obj {
        let tag = raw
            .get("tag")
            .and_then(Value::as_str)
            .unwrap_or("dns-module")
            .to_string();
        (Value::Object(std::mem::take(&mut raw)), tag)
    } else {
        let direct_addrs =
            crate::dns::split_dns_addresses(&dns.direct_dns, crate::dns::DEFAULT_DIRECT_DNS);
        let remote_addrs =
            crate::dns::split_dns_addresses(&dns.remote_dns, crate::dns::DEFAULT_REMOTE_DNS);
        let bootstrap_addrs = crate::dns::split_dns_addresses(
            &dns.bootstrap_dns,
            crate::dns::DEFAULT_BOOTSTRAP_DNS,
        );
        let hosts = crate::dns::effective_hosts(dns);
        let expected = crate::dns::parse_expected_ips(&dns.direct_expected_ips);
        let expected_entries: Vec<String> = expected
            .cidrs
            .iter()
            .cloned()
            .chain(expected.regions.iter().map(|r| format!("geoip:{r}")))
            .collect();

        // DNS server hostnames need bootstrap resolution domains.
        let mut bootstrap_domains: Vec<String> = Vec::new();
        for addr in direct_addrs.iter().chain(remote_addrs.iter()) {
            if let Some(host) = singbox_dns_server_host(addr)
                && !bootstrap_domains.iter().any(|d| d == &format!("full:{host}"))
            {
                bootstrap_domains.push(format!("full:{host}"));
            }
        }

        let mut servers: Vec<Value> = Vec::new();
        if !bootstrap_domains.is_empty() {
            for addr in &bootstrap_addrs {
                servers.push(xray_dns_address_entry(
                    addr,
                    Some(&bootstrap_domains),
                    None,
                    None,
                    true,
                    false,
                ));
            }
        }

        let dns_rules: Vec<&RoutingRule> = settings
            .routing
            .rules
            .iter()
            .filter(|r| r.enabled && matches!(r.rule_type, RuleType::Dns | RuleType::All))
            .collect();
        let all_rule_domains: Vec<String> = dns_rules
            .iter()
            .filter(|r| dns_target_kind(&r.outbound) != DnsTargetKind::Block)
            .flat_map(|r| xray_rule_domains(r))
            .collect();
        let proxy_rule_domains: Vec<String> = dns_rules
            .iter()
            .filter(|r| dns_target_kind(&r.outbound) == DnsTargetKind::Remote)
            .flat_map(|r| xray_rule_domains(r))
            .collect();

        if dns.fakeip_enabled {
            let mut fake_domains: Vec<String> = if dns.fakeip_global {
                if all_rule_domains.is_empty() {
                    vec!["regexp:.*".to_string()]
                } else {
                    all_rule_domains.clone()
                }
            } else {
                proxy_rule_domains.clone()
            };
            if !fake_domains.is_empty() {
                fake_domains.sort();
                fake_domains.dedup();
                servers.push(json!({
                    "address": "fakedns",
                    "domains": fake_domains,
                    "skipFallback": true,
                }));
            }
        }

        for rule in &dns_rules {
            let domains = xray_rule_domains(rule);
            if domains.is_empty() {
                continue;
            }
            match dns_target_kind(&rule.outbound) {
                DnsTargetKind::Block => {}
                DnsTargetKind::Direct => {
                    let matching_regions: Vec<String> = expected
                        .regions
                        .iter()
                        .filter(|region| {
                            rule.geosite
                                .iter()
                                .any(|g| crate::dns::geosite_matches_region(g, region))
                        })
                        .cloned()
                        .collect();
                    let apply_expected = if !expected.regions.is_empty() {
                        !matching_regions.is_empty()
                    } else {
                        !expected.cidrs.is_empty()
                    };
                    let exp = apply_expected.then_some(expected_entries.as_slice());
                    for (i, addr) in direct_addrs.iter().enumerate() {
                        servers.push(xray_dns_address_entry(
                            addr,
                            Some(&domains),
                            exp,
                            Some("direct-dns"),
                            true,
                            i + 1 == direct_addrs.len(),
                        ));
                    }
                    needs_direct = true;
                }
                DnsTargetKind::Remote => {
                    for (i, addr) in remote_addrs.iter().enumerate() {
                        servers.push(xray_dns_address_entry(
                            addr,
                            Some(&domains),
                            None,
                            None,
                            true,
                            i + 1 == remote_addrs.len(),
                        ));
                    }
                }
            }
        }

        let use_direct_dns = settings
            .routing
            .default_outbound
            .trim()
            .eq_ignore_ascii_case("direct");
        if use_direct_dns {
            for (i, addr) in direct_addrs.iter().enumerate() {
                servers.push(xray_dns_address_entry(
                    addr,
                    None,
                    None,
                    Some("direct-dns"),
                    false,
                    i + 1 == direct_addrs.len(),
                ));
            }
            needs_direct = true;
        } else {
            for addr in &remote_addrs {
                servers.push(xray_dns_address_entry(
                    addr, None, None, None, false, false,
                ));
            }
        }

        let mut obj = Map::new();
        if !hosts.is_empty() {
            let hosts_map: Map<String, Value> = hosts
                .iter()
                .map(|(h, ips)| (h.clone(), json!(ips)))
                .collect();
            obj.insert("hosts".to_string(), Value::Object(hosts_map));
        }
        if dns.use_system_hosts {
            obj.insert("useSystemHosts".to_string(), Value::Bool(true));
        }
        obj.insert("servers".to_string(), Value::Array(servers));
        obj.insert(
            "tag".to_string(),
            Value::String("dns-module".to_string()),
        );
        obj.insert("disableFallbackIfMatch".to_string(), Value::Bool(true));
        if dns.serve_stale {
            obj.insert("serveStale".to_string(), Value::Bool(true));
        }
        if dns.parallel_query {
            obj.insert("enableParallelQuery".to_string(), Value::Bool(true));
        }
        if dns.block_aaaa || !settings.ipv6_enabled {
            obj.insert("queryStrategy".to_string(), Value::String("UseIPv4".to_string()));
        }
        (Value::Object(obj), "dns-module".to_string())
    };

    // Route DNS module queries through the final outbound and direct-tagged
    // name servers directly (matching Xray's DNS inbound tags).
    if let Some(Value::Array(servers)) = dns_value.get("servers") {
        let has_direct_tag = servers.iter().any(|s| {
            s.get("tag").and_then(Value::as_str) == Some("direct-dns")
        });
        if has_direct_tag {
            routing_rules.push(json!({
                "type": "field",
                "inboundTag": ["direct-dns"],
                "outboundTag": "direct"
            }));
            needs_direct = true;
        }
    }
    let target = resolve_xray_target(
        &settings.routing.default_outbound,
        outbound_refs,
        group_refs,
    );
    let mut dns_route = Map::new();
    dns_route.insert("type".to_string(), Value::String("field".to_string()));
    dns_route.insert("inboundTag".to_string(), json!([tag]));
    if target.is_balancer {
        dns_route.insert("balancerTag".to_string(), Value::String(target.outbound.clone()));
    } else {
        dns_route.insert("outboundTag".to_string(), Value::String(target.outbound.clone()));
        if target.outbound == "direct" {
            needs_direct = true;
        } else if target.outbound == "block" {
            needs_block = true;
        }
    }
    routing_rules.push(Value::Object(dns_route));

    Ok(Some(XrayDnsBuild {
        dns: dns_value,
        fakedns,
        routing_rules,
        needs_direct,
        needs_block,
    }))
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
        Protocol::Socks | Protocol::Http | Protocol::Masque | Protocol::Custom => {}
    }
    if p.tls == TlsMode::Reality {
        let pk =
            trim_opt(&p.public_key).ok_or_else(|| "reality requires a public key".to_string())?;
        normalize_reality_key_raw(&pk)?;
    }
    Ok(())
}

/// Validate the core connection fields shared by manual profiles and generated
/// configs (address/port, required credentials, key formats). Unsupported
/// transport combinations are reported separately by `sing_box_supported` /
/// `xray_supported` so profiles such as MASQUE can still be stored and listed.
pub fn validate_profile_basic(p: &Profile) -> Result<(), String> {
    basic_check(p)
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
        Protocol::Masque => {
            return Err(
                "MASQUE is not supported by sing-box — use a custom config or a compatible core"
                    .to_string(),
            );
        }
        Protocol::Custom => {
            return Err("custom profile uses a full config; resolve its core explicitly".to_string());
        }
        _ => {}
    }
    basic_check(p)?;

    let network = normalize_network(&p.network);
    match p.protocol {
        Protocol::Naive => {
            if p.tls == TlsMode::Reality {
                return Err("Naive proxy does not support Reality".to_string());
            }
            if !matches!(network.as_str(), "tcp" | "quic") {
                return Err(format!(
                    "transport '{network}' is not supported for Naive by sing-box"
                ));
            }
        }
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
        "tcp" | "ws" | "grpc" | "xhttp" | "httpupgrade" | "kcp" => {}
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
    if p.protocol == Protocol::Custom {
        return custom_config_core(p).ok() == Some(CoreChoice::Xray);
    }
    xray_supported(p).is_ok() && sing_box_supported(p).is_err()
}

/// True when either engine can connect this profile (auto core selection).
pub fn is_connectable(p: &Profile) -> bool {
    if p.protocol == Protocol::Custom {
        return custom_config_core(p).is_ok();
    }
    sing_box_supported(p).is_ok() || xray_supported(p).is_ok()
}

// ---------------------------------------------------------------------------
// Custom full configs, core resolution, templates

/// Parse a raw custom config string into a JSON object value.
pub fn parse_custom_config_value(raw: &str) -> Result<Value, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::InvalidProfile(
            "custom config is empty".to_string(),
        ));
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|e| ConfigError::InvalidProfile(format!("custom config is not valid JSON: {e}")))?;
    if !value.is_object() {
        return Err(ConfigError::InvalidProfile(
            "custom config must be a JSON object".to_string(),
        ));
    }
    Ok(value)
}

/// Detect whether a full config JSON object is a sing-box or Xray config.
pub fn detect_config_core_value(value: &Value) -> Result<CoreChoice, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "config must be a JSON object".to_string())?;
    let mut sing = 0usize;
    let mut xray = 0usize;
    for key in ["inbounds", "outbounds", "endpoints"] {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            for item in arr {
                let Some(m) = item.as_object() else {
                    continue;
                };
                if m.get("type").and_then(Value::as_str).is_some() {
                    sing += 1;
                }
                if m.get("protocol").and_then(Value::as_str).is_some() {
                    xray += 1;
                }
                if m.get("streamSettings").is_some() {
                    xray += 1;
                }
            }
        }
    }
    if obj.contains_key("route") || obj.contains_key("experimental") {
        sing += 1;
    }
    if obj.contains_key("routing") {
        xray += 1;
    }
    if sing > 0 && xray > 0 {
        return Err("config mixes sing-box and Xray shapes; pick a core explicitly".to_string());
    }
    if sing > 0 {
        return Ok(CoreChoice::SingBox);
    }
    if xray > 0 {
        return Ok(CoreChoice::Xray);
    }
    // Fall back to recognizable top-level sections.
    if obj.contains_key("log") || obj.contains_key("dns") || obj.contains_key("inbounds") {
        if obj.get("inbounds").and_then(Value::as_array).is_some_and(|a| {
            a.iter().any(|i| i.get("type").is_some())
        }) {
            return Ok(CoreChoice::SingBox);
        }
    }
    Err("could not tell whether the config is Xray or sing-box".to_string())
}

/// Core (sing-box/Xray) for a `Protocol::Custom` profile's raw config.
pub fn custom_config_core(p: &Profile) -> Result<CoreChoice, String> {
    let raw = p
        .raw_config
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "custom profile has no raw config".to_string())?;
    let value = parse_custom_config_value(raw).map_err(|e| e.to_string())?;
    if let Some(choice) = p.core_choice.filter(|c| !c.is_auto()) {
        return Ok(choice);
    }
    detect_config_core_value(&value)
}

fn require_core_support(p: &Profile, choice: CoreChoice) -> Result<CoreChoice, String> {
    match choice {
        CoreChoice::SingBox => {
            if p.protocol == Protocol::Custom {
                return Ok(CoreChoice::SingBox);
            }
            sing_box_supported(p).map(|()| CoreChoice::SingBox)
        }
        CoreChoice::Xray => {
            if p.protocol == Protocol::Custom {
                return Ok(CoreChoice::Xray);
            }
            xray_supported(p).map(|()| CoreChoice::Xray)
        }
        CoreChoice::Auto => Err("auto is not a concrete core".to_string()),
    }
}

/// Resolve which core should run `profile`, honouring a per-profile override,
/// the per-protocol core map in `settings`, and protocol support. Returns a
/// concrete `SingBox` or `Xray` choice or a human-readable reason.
pub fn resolve_profile_core(p: &Profile, settings: &Settings) -> Result<CoreChoice, String> {
    if p.protocol == Protocol::Custom {
        let detected = custom_config_core(p)?;
        let choice = match p.core_choice {
            Some(c) if !c.is_auto() => c,
            _ => match settings.core_for("custom") {
                CoreChoice::Auto => detected,
                c => c,
            },
        };
        return Ok(choice);
    }
    if let Some(choice) = p.core_choice.filter(|c| !c.is_auto()) {
        return require_core_support(p, choice).map_err(|e| {
            format!(
                "{} is mapped to {} but is not supported: {e}",
                p.protocol.label(),
                choice.label()
            )
        });
    }
    match settings.core_for(p.protocol.tag()) {
        CoreChoice::SingBox => require_core_support(p, CoreChoice::SingBox).map_err(|e| {
            format!(
                "{} is mapped to sing-box but is not supported: {e}",
                p.protocol.label()
            )
        }),
        CoreChoice::Xray => require_core_support(p, CoreChoice::Xray).map_err(|e| {
            format!(
                "{} is mapped to Xray but is not supported: {e}",
                p.protocol.label()
            )
        }),
        CoreChoice::Auto => match sing_box_supported(p) {
            Ok(()) => Ok(CoreChoice::SingBox),
            Err(sb_err) => match xray_supported(p) {
                Ok(()) => Ok(CoreChoice::Xray),
                Err(xray_err) => {
                    if p.protocol == Protocol::Masque {
                        Err("MASQUE requires a custom config or a compatible third-party core"
                            .to_string())
                    } else {
                        Err(format!("{sb_err}; {xray_err}"))
                    }
                }
            },
        },
    }
}

/// True when `profile` is connectable under `settings`' core mapping.
pub fn is_connectable_with(p: &Profile, settings: &Settings) -> bool {
    resolve_profile_core(p, settings).is_ok()
}

fn deep_merge_json(base: &mut Value, overlay: &Value) {
    match (base, overlay) {
        (Value::Object(base_map), Value::Object(overlay_map)) => {
            for (k, v) in overlay_map {
                match base_map.get_mut(k) {
                    Some(existing) => deep_merge_json(existing, v),
                    None => {
                        base_map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (slot, _) => {
            *slot = overlay.clone();
        }
    }
}

/// Merge a custom template JSON object into a generated config. Template keys
/// recursively override generated values; template arrays/scalars replace.
pub fn merge_template_json(base: Value, template: Option<&str>) -> Result<Value, ConfigError> {
    let Some(template) = template.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(base);
    };
    let overlay: Value = serde_json::from_str(template)
        .map_err(|e| ConfigError::InvalidValue(format!("template is not valid JSON: {e}")))?;
    if !overlay.is_object() {
        return Err(ConfigError::InvalidValue(
            "template must be a JSON object".to_string(),
        ));
    }
    if !base.is_object() {
        return Err(ConfigError::InvalidValue(
            "base config must be a JSON object".to_string(),
        ));
    }
    let mut merged = base;
    deep_merge_json(&mut merged, &overlay);
    Ok(merged)
}

/// Apply a template string to an existing config value.
pub fn apply_config_template(base: Value, template: Option<&str>) -> Result<Value, ConfigError> {
    merge_template_json(base, template)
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

fn singbox_transport(
    p: &Profile,
    settings: Option<&Settings>,
) -> Result<Option<Value>, ConfigError> {
    let network = normalize_network(&p.network);
    let user_agent = settings.and_then(|s| effective_user_agent(p, s));
    match network.as_str() {
        "tcp" => Ok(None),
        "ws" => {
            let mut m = Map::new();
            insert_str(&mut m, "type", "ws");
            m.insert(
                "path".to_string(),
                Value::String(p.path.clone().unwrap_or_else(|| "/".to_string())),
            );
            let mut headers = Map::new();
            if let Some(host) = trim_opt(&p.host) {
                headers.insert("Host".to_string(), Value::String(host));
            }
            if let Some(ua) = user_agent {
                headers.insert("User-Agent".to_string(), Value::String(ua));
            }
            if !headers.is_empty() {
                m.insert("headers".to_string(), Value::Object(headers));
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
            if let Some(settings) = settings {
                let grpc = effective_grpc(p, settings);
                if grpc.idle_timeout > 0 {
                    m.insert(
                        "idle_timeout".to_string(),
                        Value::String(format!("{}s", grpc.idle_timeout)),
                    );
                }
                if grpc.health_check_timeout > 0 {
                    m.insert(
                        "ping_timeout".to_string(),
                        Value::String(format!("{}s", grpc.health_check_timeout)),
                    );
                }
                if grpc.permit_without_stream {
                    m.insert("permit_without_stream".to_string(), Value::Bool(true));
                }
            }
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
            if let Some(ua) = user_agent {
                m.insert("headers".to_string(), json!({ "User-Agent": ua }));
            }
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
            if let Some(ua) = user_agent {
                m.insert("headers".to_string(), json!({ "User-Agent": ua }));
            }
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
    settings: Option<&Settings>,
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
    let fingerprint = if let Some(settings) = settings {
        effective_fingerprint(p, settings, p.tls == TlsMode::Reality)
    } else {
        trim_opt(&p.fingerprint).or_else(|| {
            if p.tls == TlsMode::Reality {
                Some("chrome".to_string())
            } else {
                None
            }
        })
    };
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
    if let Some(settings) = settings
        && p.protocol != Protocol::Naive
        && effective_fragment(p, settings).enabled
    {
        tls.insert("fragment".to_string(), Value::Bool(true));
    }
    Ok(Some(Value::Object(tls)))
}

enum SingboxNode {
    Outbound(Value),
    Endpoint(Value),
}

fn naive_tls_object(p: &Profile) -> Value {
    let mut tls = Map::new();
    tls.insert("enabled".to_string(), Value::Bool(true));
    if let Some(sni) = trim_opt(&p.sni) {
        tls.insert("server_name".to_string(), Value::String(sni));
    }
    // sing-box's naive outbound rejects insecure/alpn/utls/reality fields.
    Value::Object(tls)
}

#[allow(dead_code)]
fn singbox_outbound(p: &Profile, tag: &str) -> Result<SingboxNode, ConfigError> {
    singbox_outbound_with_detour_settings(p, tag, None, None)
}

#[allow(dead_code)]
fn singbox_outbound_with_detour(
    p: &Profile,
    tag: &str,
    detour: Option<&str>,
) -> Result<SingboxNode, ConfigError> {
    singbox_outbound_with_detour_settings(p, tag, detour, None)
}

fn singbox_outbound_with_detour_settings(
    p: &Profile,
    tag: &str,
    detour: Option<&str>,
    settings: Option<&Settings>,
) -> Result<SingboxNode, ConfigError> {
    sing_box_supported(p).map_err(ConfigError::Unsupported)?;
    let mut m = Map::new();
    insert_str(&mut m, "tag", tag);
    insert_str(&mut m, "server", p.address.trim());
    m.insert("server_port".to_string(), json!(p.port));
    if let Some(detour) = trim_opt(&detour.map(str::to_string)) {
        m.insert("detour".to_string(), Value::String(detour));
    }

    match p.protocol {
        Protocol::Vless => {
            insert_str(&mut m, "type", "vless");
            insert_str(&mut m, "uuid", p.uuid.as_deref().unwrap_or("").trim());
            if let Some(flow) = trim_opt(&p.flow)
                && !flow.eq_ignore_ascii_case("none")
            {
                m.insert("flow".to_string(), Value::String(flow));
            }
            if let Some(tls) = singbox_tls_object(p, None, false, settings)? {
                m.insert("tls".to_string(), tls);
            }
            if let Some(t) = singbox_transport(p, settings)? {
                m.insert("transport".to_string(), t);
            }
        }
        Protocol::Vmess => {
            insert_str(&mut m, "type", "vmess");
            insert_str(&mut m, "uuid", p.uuid.as_deref().unwrap_or("").trim());
            m.insert("alter_id".to_string(), json!(p.alter_id));
            let security = trim_opt(&p.encryption).unwrap_or_else(|| "auto".to_string());
            m.insert("security".to_string(), Value::String(security));
            if let Some(tls) = singbox_tls_object(p, None, false, settings)? {
                m.insert("tls".to_string(), tls);
            }
            if let Some(t) = singbox_transport(p, settings)? {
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
            if let Some(tls) = singbox_tls_object(p, None, false, settings)? {
                m.insert("tls".to_string(), tls);
            }
            if let Some(t) = singbox_transport(p, settings)? {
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
            let (up, down) = match settings {
                Some(s) => (
                    p.up_mbps.or_else(|| {
                        (s.hysteria.up_mbps > 0).then_some(s.hysteria.up_mbps)
                    }),
                    p.down_mbps.or_else(|| {
                        (s.hysteria.down_mbps > 0).then_some(s.hysteria.down_mbps)
                    }),
                ),
                None => (p.up_mbps, p.down_mbps),
            };
            if let Some(up) = up
                && up > 0
            {
                m.insert("up_mbps".to_string(), json!(up));
            }
            if let Some(down) = down
                && down > 0
            {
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
                if let Some(settings) = settings {
                    let hop = settings.hysteria.hop_interval_secs;
                    let hop = if hop >= 5 { hop } else { 30 };
                    m.insert(
                        "hop_interval".to_string(),
                        Value::String(format!("{hop}s")),
                    );
                }
            }
            if let Some(tls) = singbox_tls_object(p, Some("h3"), true, settings)? {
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
            if let Some(tls) = singbox_tls_object(p, Some("h3"), true, settings)? {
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
            if let Some(tls) = singbox_tls_object(p, None, true, settings)? {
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
            if let Some(tls) = singbox_tls_object(p, None, false, settings)? {
                m.insert("tls".to_string(), tls);
            }
        }
        Protocol::Naive => {
            insert_str(&mut m, "type", "naive");
            insert_str(&mut m, "username", p.username.as_deref().unwrap_or("").trim());
            insert_str(&mut m, "password", p.password.as_deref().unwrap_or("").trim());
            if normalize_network(&p.network) == "quic" {
                m.insert("quic".to_string(), Value::Bool(true));
            }
            m.insert("tls".to_string(), naive_tls_object(p));
        }
        Protocol::WireGuard => {
            return singbox_wireguard_endpoint_with_detour_settings(p, tag, detour, settings);
        }
        other => {
            return Err(ConfigError::Unsupported(format!(
                "{} is not supported by sing-box",
                other.label()
            )));
        }
    }

    if let Some(settings) = settings {
        let mux = effective_mux(p, settings);
        if mux.enabled
            && matches!(
                p.protocol,
                Protocol::Vless | Protocol::Vmess | Protocol::Trojan | Protocol::Shadowsocks
            )
        {
            let mut mm = Map::new();
            mm.insert("enabled".to_string(), Value::Bool(true));
            insert_str(
                &mut mm,
                "protocol",
                valid_singbox_mux_protocol(&mux.singbox_protocol),
            );
            if mux.singbox_max_connections > 0 {
                mm.insert(
                    "max_connections".to_string(),
                    json!(mux.singbox_max_connections),
                );
            }
            if mux.singbox_padding {
                mm.insert("padding".to_string(), Value::Bool(true));
            }
            m.insert("multiplex".to_string(), Value::Object(mm));
        }
        apply_singbox_dial(&mut m, p, detour, Some(settings));
    }
    Ok(SingboxNode::Outbound(Value::Object(m)))
}

#[allow(dead_code)]
fn singbox_wireguard_endpoint(p: &Profile, tag: &str) -> Result<SingboxNode, ConfigError> {
    singbox_wireguard_endpoint_with_detour(p, tag, None)
}

fn singbox_wireguard_endpoint_with_detour(
    p: &Profile,
    tag: &str,
    detour: Option<&str>,
) -> Result<SingboxNode, ConfigError> {
    singbox_wireguard_endpoint_with_detour_settings(p, tag, detour, None)
}

fn singbox_wireguard_endpoint_with_detour_settings(
    p: &Profile,
    tag: &str,
    detour: Option<&str>,
    settings: Option<&Settings>,
) -> Result<SingboxNode, ConfigError> {
    sing_box_supported(p).map_err(ConfigError::Unsupported)?;
    let mut m = Map::new();
    insert_str(&mut m, "type", "wireguard");
    insert_str(&mut m, "tag", tag);
    if let Some(detour) = trim_opt(&detour.map(str::to_string)) {
        m.insert("detour".to_string(), Value::String(detour));
    }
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
    apply_singbox_dial(&mut m, p, detour, settings);
    Ok(SingboxNode::Endpoint(Value::Object(m)))
}

fn singbox_base_inbound(tag: &str, listen: &str, mixed_port: u16) -> Value {
    json!({
        "type": "mixed",
        "tag": tag,
        "listen": listen,
        "listen_port": mixed_port
    })
}

const DEFAULT_GROUP_TEST_URL: &str = "https://www.gstatic.com/generate_204";

fn profile_detour_ref(p: &Profile) -> Option<&str> {
    [p.detour.as_deref(), p.previous_proxy.as_deref(), p.next_proxy.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
}

struct PoolProfile<'a> {
    profile: &'a Profile,
    base: String,
    tag: String,
}

fn detour_target_idx(
    pool: &[PoolProfile<'_>],
    ref_map: &HashMap<String, usize>,
    idx: usize,
) -> Option<usize> {
    let reference = profile_detour_ref(pool[idx].profile)?;
    let target = *ref_map.get(&reference.to_lowercase())?;
    if target == idx || target >= pool.len() {
        return None;
    }
    // Reject cycles (A -> B -> A).
    let mut cur = target;
    let mut steps = 0usize;
    while steps < 32 {
        steps += 1;
        if cur == idx {
            return None;
        }
        let Some(next_ref) = profile_detour_ref(pool[cur].profile) else {
            return Some(target);
        };
        let Some(next) = ref_map.get(&next_ref.to_lowercase()).copied() else {
            return Some(target);
        };
        if next == cur {
            return Some(target);
        }
        cur = next;
    }
    None
}

fn reachable_group(start: usize, target: usize, edges: &[Vec<usize>]) -> bool {
    let mut stack = vec![start];
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if node == target {
            return true;
        }
        if !seen.insert(node) {
            continue;
        }
        if let Some(next) = edges.get(node) {
            stack.extend(next.iter().copied());
        }
    }
    false
}

fn singbox_policy_group_outbound(group: &PolicyGroup, tag: &str, members: &[String]) -> Value {
    let mut m = Map::new();
    match group.kind {
        PolicyGroupKind::UrlTest => {
            insert_str(&mut m, "type", "urltest");
            insert_str(&mut m, "tag", tag);
            m.insert("outbounds".to_string(), json!(members));
            insert_str(
                &mut m,
                "url",
                group.test_url_or(DEFAULT_GROUP_TEST_URL),
            );
            insert_str(
                &mut m,
                "interval",
                format!("{}s", group.interval_or(180)),
            );
            if group.tolerance_ms > 0 {
                m.insert("tolerance".to_string(), json!(group.tolerance_ms));
            }
        }
        // sing-box 1.13 has selector/urltest only. Selector, fallback and
        // load-balance groups emit an ordered selector (first member default);
        // sing-box's Clash API can still switch members manually.
        PolicyGroupKind::Selector
        | PolicyGroupKind::Fallback
        | PolicyGroupKind::LoadBalance => {
            insert_str(&mut m, "type", "selector");
            insert_str(&mut m, "tag", tag);
            m.insert("outbounds".to_string(), json!(members));
            if let Some(first) = members.first() {
                insert_str(&mut m, "default", first.clone());
            }
        }
    }
    Value::Object(m)
}

/// Build a multi-profile sing-box config with policy groups, detours, a
/// `selector` tagged `proxy`, mixed inbound, Clash API, WireGuard endpoints,
/// route rules and an optional full-config JSON template.
pub fn build_singbox_pool_with_groups(
    profiles: &[Profile],
    groups: &[PolicyGroup],
    opts: &PoolOptions<'_>,
    template: Option<&str>,
) -> Result<Value, ConfigError> {
    build_singbox_pool_with_groups_inner(profiles, groups, opts, template, None)
}

/// Pool builder applying connection/tuning `settings` (sniffing, mux,
/// fragmentation, cache_file, IPv6, local binding, happy eyeballs, defaults).
pub fn build_singbox_pool_with_settings(
    profiles: &[Profile],
    groups: &[PolicyGroup],
    opts: &PoolOptions<'_>,
    template: Option<&str>,
    settings: &Settings,
) -> Result<Value, ConfigError> {
    build_singbox_pool_with_groups_inner(profiles, groups, opts, template, Some(settings))
}

fn build_singbox_pool_with_groups_inner(
    profiles: &[Profile],
    groups: &[PolicyGroup],
    opts: &PoolOptions<'_>,
    template: Option<&str>,
    settings: Option<&Settings>,
) -> Result<Value, ConfigError> {
    let mut used_tags: HashSet<String> = HashSet::new();
    let mut outbounds: Vec<Value> = Vec::new();
    let mut endpoints: Vec<Value> = Vec::new();
    let mut node_tags: Vec<String> = Vec::new();
    let mut active_match: Option<String> = None;
    let mut pool: Vec<PoolProfile<'_>> = Vec::new();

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
        if (opts.active_tag == Some(base.as_str()) || opts.active_tag == Some(tag.as_str()))
            && active_match.is_none()
        {
            active_match = Some(tag.clone());
        }
        pool.push(PoolProfile {
            profile,
            base,
            tag,
        });
    }
    if pool.is_empty() {
        return Err(ConfigError::NoProfiles);
    }

    let mut ref_map: HashMap<String, usize> = HashMap::new();
    for (idx, entry) in pool.iter().enumerate() {
        for key in [
            entry.base.as_str(),
            entry.tag.as_str(),
            entry.profile.remarks.trim(),
            entry.profile.id.trim(),
        ] {
            let key = key.trim().to_lowercase();
            if !key.is_empty() {
                ref_map.entry(key).or_insert(idx);
            }
        }
    }
    let mut profile_ref_to_tag: HashMap<String, String> = HashMap::new();
    for entry in &pool {
        for key in [
            entry.base.as_str(),
            entry.tag.as_str(),
            entry.profile.remarks.trim(),
            entry.profile.id.trim(),
        ] {
            let key = key.trim().to_lowercase();
            if !key.is_empty() {
                profile_ref_to_tag
                    .entry(key)
                    .or_insert_with(|| entry.tag.clone());
            }
        }
    }

    for (idx, entry) in pool.iter().enumerate() {
        let detour = detour_target_idx(&pool, &ref_map, idx)
            .map(|target| pool[target].tag.clone());
        let node = singbox_outbound_with_detour_settings(
            entry.profile,
            &entry.tag,
            detour.as_deref(),
            settings,
        )?;
        match node {
            SingboxNode::Outbound(v) => outbounds.push(v),
            SingboxNode::Endpoint(v) => endpoints.push(v),
        }
        node_tags.push(entry.tag.clone());
    }

    // ---- Policy groups ---------------------------------------------------
    let reserved_group = |tag: &str| {
        matches!(
            tag,
            "proxy" | "direct" | "dns-out" | "block"
        )
    };
    let mut group_entries: Vec<(usize, &PolicyGroup, String)> = Vec::new();
    for (gi, group) in groups.iter().enumerate() {
        if !group.enabled || group.members.is_empty() {
            continue;
        }
        let base = group.outbound_tag();
        let mut tag = base.clone();
        let mut n = 2usize;
        while used_tags.contains(&tag) || reserved_group(&tag) {
            tag = format!("{base}-{n}");
            n += 1;
        }
        used_tags.insert(tag.clone());
        group_entries.push((gi, group, tag));
    }
    let mut group_pos_by_orig: HashMap<usize, usize> = HashMap::new();
    for (pos, (orig, _, _)) in group_entries.iter().enumerate() {
        group_pos_by_orig.insert(*orig, pos);
    }
    let mut group_ref_map: HashMap<String, usize> = HashMap::new();
    for (pos, (_, group, tag)) in group_entries.iter().enumerate() {
        for key in [
            group.id.trim(),
            group.name.trim(),
            tag.as_str(),
        ] {
            let key = key.to_lowercase();
            if !key.is_empty() {
                group_ref_map.entry(key).or_insert(pos);
            }
        }
    }

    enum RawMember {
        Tag(String),
        Group(usize),
    }
    let mut raw_members: Vec<Vec<RawMember>> = Vec::new();
    let mut group_edges: Vec<Vec<usize>> = Vec::new();
    for (_, group, _) in &group_entries {
        let mut members = Vec::new();
        let mut edges = Vec::new();
        let mut seen = HashSet::new();
        for member in &group.members {
            let lower = member.trim().to_lowercase();
            if lower.is_empty() || !seen.insert(lower.clone()) {
                continue;
            }
            if lower == "direct" {
                members.push(RawMember::Tag("direct".to_string()));
            } else if let Some(tag) = profile_ref_to_tag.get(&lower) {
                members.push(RawMember::Tag(tag.clone()));
            } else if let Some(&pos) = group_ref_map.get(&lower) {
                members.push(RawMember::Group(pos));
                edges.push(pos);
            }
        }
        raw_members.push(members);
        group_edges.push(edges);
    }

    let mut group_tags_out: Vec<String> = Vec::new();
    let mut group_outbounds: Vec<Value> = Vec::new();
    let emitted_group_positions: HashSet<usize> = (0..group_entries.len()).collect();
    let _ = &emitted_group_positions;
    for (pos, (_, group, tag)) in group_entries.iter().enumerate() {
        let mut member_tags: Vec<String> = Vec::new();
        for raw in &raw_members[pos] {
            match raw {
                RawMember::Tag(t) => member_tags.push(t.clone()),
                RawMember::Group(other) => {
                    if *other == pos {
                        continue;
                    }
                    // Skip an edge that would close a cycle in the group graph.
                    if reachable_group(*other, pos, &group_edges) {
                        continue;
                    }
                    let (_, _, other_tag) = &group_entries[*other];
                    if !member_tags.contains(other_tag) {
                        member_tags.push(other_tag.clone());
                    }
                }
            }
        }
        if member_tags.is_empty() {
            continue;
        }
        group_outbounds.push(singbox_policy_group_outbound(group, tag, &member_tags));
        group_tags_out.push(tag.clone());
    }

    if active_match.is_none()
        && let Some(active) = opts.active_tag
        && let Some(&pos) = group_ref_map.get(&active.trim().to_lowercase())
    {
        active_match = Some(group_entries[pos].2.clone());
    }

    let active = active_match.unwrap_or_else(|| node_tags[0].clone());
    let mut selector_outs = vec![active.clone()];
    for tag in node_tags.iter().chain(group_tags_out.iter()) {
        if tag != &active && !selector_outs.contains(tag) {
            selector_outs.push(tag.clone());
        }
    }
    let selector = json!({
        "type": "selector",
        "tag": "proxy",
        "outbounds": selector_outs,
        "default": active
    });

    let mut group_ref_to_tag: HashMap<String, String> = HashMap::new();
    for (_, group, tag) in &group_entries {
        for key in [
            group.id.trim(),
            group.name.trim(),
            tag.as_str(),
            group.outbound_tag().as_str(),
        ] {
            let key = key.to_lowercase();
            if !key.is_empty() {
                group_ref_to_tag
                    .entry(key)
                    .or_insert_with(|| tag.clone());
            }
        }
    }

    let mut all_outbounds = vec![selector];
    all_outbounds.extend(outbounds);
    all_outbounds.extend(group_outbounds);
    all_outbounds.push(json!({ "type": "direct", "tag": "direct" }));

    let mut rules = Vec::new();
    let mut rule_sets_builder = SingboxRuleSets::default();
    let mut final_outbound = "proxy".to_string();
    if let Some(settings) = settings {
        if settings.fragment.final_split {
            rules.push(json!({ "action": "route-options", "tls_fragment": true }));
        }
        if !settings.ipv6_enabled {
            rules.push(json!({ "ip_version": 6, "action": "reject" }));
        }
        if settings.sniffing.enabled {
            rules.push(singbox_sniff_rule(settings));
        }
        rules.extend(singbox_tun_rules(&settings.tun));
        if opts.bypass_lan {
            rules.push(json!({ "ip_is_private": true, "outbound": "direct" }));
        }
        for rule in &settings.routing.rules {
            if let Some(v) = build_singbox_rule(
                rule,
                &profile_ref_to_tag,
                &group_ref_to_tag,
                &mut rule_sets_builder,
            ) {
                rules.push(v);
            }
        }
        let strategy =
            canonical_singbox_optional_strategy(&settings.routing.freedom_domain_strategy_singbox);
        if !strategy.is_empty() {
            rules.push(json!({ "action": "resolve", "strategy": strategy }));
        }
        final_outbound = resolve_singbox_target(
            &settings.routing.default_outbound,
            &profile_ref_to_tag,
            &group_ref_to_tag,
        );
        if final_outbound == "block" {
            all_outbounds.push(json!({ "type": "block", "tag": "block" }));
        }
    } else {
        rules.push(json!({ "action": "sniff" }));
        if opts.bypass_lan {
            rules.push(json!({ "ip_is_private": true, "outbound": "direct" }));
        }
    }

    let mut root = Map::new();
    let sb_log_level = settings
        .map(|s| singbox_log_level(&s.log.level))
        .unwrap_or("warn");
    root.insert("log".to_string(), json!({ "level": sb_log_level }));
    root.insert(
        "experimental".to_string(),
        json!({
            "clash_api": {
                "external_controller": format!("127.0.0.1:{}", opts.api_port)
            }
        }),
    );
    if let Some(settings) = settings
        && !settings.ipv6_enabled
    {
        root.insert(
            "dns".to_string(),
            json!({ "servers": [{ "type": "local", "tag": "local" }] }),
        );
    }
    root.insert(
        "inbounds".to_string(),
        Value::Array(singbox_inbounds(settings, opts.mixed_port)?),
    );
    root.insert("outbounds".to_string(), Value::Array(all_outbounds));
    if !endpoints.is_empty() {
        root.insert("endpoints".to_string(), Value::Array(endpoints));
    }
    if let Some(settings) = settings
        && settings.dns.enabled
    {
        let dns_value = build_singbox_dns(settings, &mut rule_sets_builder)?;
        root.insert("dns".to_string(), dns_value);
    }
    let default_routing = RoutingSettings::default();
    let routing_ref = settings.map(|s| &s.routing).unwrap_or(&default_routing);
    let rule_sets = rule_sets_builder.into_json(routing_ref);
    apply_singbox_route(&mut root, rules, settings, final_outbound, rule_sets);
    apply_singbox_experimental_cache(&mut root, settings);
    let merged = merge_template_json(Value::Object(root), template)?;
    apply_singbox_mixin(merged, settings)
}

/// Build the companion sing-box TUN front-end config used by the
/// `xray_route_only` (legacy protect-style) integration: a `tun` inbound with
/// all traffic forwarded to the active core's local mixed inbound via SOCKS5.
pub fn build_singbox_tun_frontend_config(
    settings: &Settings,
    mixed_port: u16,
) -> Result<Value, ConfigError> {
    if mixed_port == 0 {
        return Err(ConfigError::InvalidValue("invalid mixed port 0".into()));
    }
    let tun = crate::tun::singbox_tun_inbound(&settings.tun, None)
        .map_err(ConfigError::InvalidValue)?;
    let mut root = Map::new();
    root.insert(
        "log".to_string(),
        json!({ "level": singbox_log_level(&settings.log.level) }),
    );
    root.insert("inbounds".to_string(), json!([tun]));
    root.insert(
        "outbounds".to_string(),
        json!([{
            "type": "socks",
            "tag": "proxy",
            "server": "127.0.0.1",
            "server_port": mixed_port,
            "version": "5"
        }]),
    );
    root.insert(
        "route".to_string(),
        json!({ "rules": [], "final": "proxy" }),
    );
    Ok(Value::Object(root))
}

/// Existing pool builder (no policy groups, no template).
pub fn build_singbox_pool(
    profiles: &[Profile],
    opts: &PoolOptions<'_>,
) -> Result<Value, ConfigError> {
    build_singbox_pool_with_groups(profiles, &[], opts, None)
}

/// Pool builder with an optional full-config JSON template.
pub fn build_singbox_pool_with_template(
    profiles: &[Profile],
    opts: &PoolOptions<'_>,
    template: Option<&str>,
) -> Result<Value, ConfigError> {
    build_singbox_pool_with_groups(profiles, &[], opts, template)
}

/// Convenience single-profile sing-box config (used if the pool fails to start).
pub fn build_singbox_single(profile: &Profile, opts: &SingleOptions) -> Result<Value, ConfigError> {
    build_singbox_single_with_template(profile, opts, None)
}

/// Single-profile sing-box config with an optional full-config JSON template.
pub fn build_singbox_single_with_template(
    profile: &Profile,
    opts: &SingleOptions,
    template: Option<&str>,
) -> Result<Value, ConfigError> {
    build_singbox_single_inner(profile, opts, template, None)
}

/// Single-profile sing-box config applying tuning `settings`.
pub fn build_singbox_single_with_settings(
    profile: &Profile,
    opts: &SingleOptions,
    template: Option<&str>,
    settings: &Settings,
) -> Result<Value, ConfigError> {
    build_singbox_single_inner(profile, opts, template, Some(settings))
}

fn build_singbox_single_inner(
    profile: &Profile,
    opts: &SingleOptions,
    template: Option<&str>,
    settings: Option<&Settings>,
) -> Result<Value, ConfigError> {
    sing_box_supported(profile).map_err(ConfigError::Unsupported)?;
    let mut root = Map::new();
    let sb_log_level = settings
        .map(|s| singbox_log_level(&s.log.level))
        .unwrap_or("warn");
    root.insert("log".to_string(), json!({ "level": sb_log_level }));
    if let Some(settings) = settings
        && !settings.ipv6_enabled
    {
        root.insert(
            "dns".to_string(),
            json!({ "servers": [{ "type": "local", "tag": "local" }] }),
        );
    }
    root.insert(
        "inbounds".to_string(),
        Value::Array(singbox_inbounds(settings, opts.mixed_port)?),
    );
    let mut profile_refs: HashMap<String, String> = HashMap::new();
    for key in [profile.id.trim(), profile.remarks.trim()] {
        let key = key.to_lowercase();
        if !key.is_empty() {
            profile_refs.entry(key).or_insert_with(|| "proxy".to_string());
        }
    }
    let empty_groups: HashMap<String, String> = HashMap::new();
    let mut rules = Vec::new();
    let mut rule_sets_builder = SingboxRuleSets::default();
    let mut final_outbound = "proxy".to_string();
    if let Some(settings) = settings {
        if effective_fragment(profile, settings).final_split {
            rules.push(json!({ "action": "route-options", "tls_fragment": true }));
        }
        if !settings.ipv6_enabled {
            rules.push(json!({ "ip_version": 6, "action": "reject" }));
        }
        if settings.sniffing.enabled {
            rules.push(singbox_sniff_rule(settings));
        }
        rules.extend(singbox_tun_rules(&settings.tun));
        for rule in &settings.routing.rules {
            if let Some(v) = build_singbox_rule(
                rule,
                &profile_refs,
                &empty_groups,
                &mut rule_sets_builder,
            ) {
                rules.push(v);
            }
        }
        let strategy =
            canonical_singbox_optional_strategy(&settings.routing.freedom_domain_strategy_singbox);
        if !strategy.is_empty() {
            rules.push(json!({ "action": "resolve", "strategy": strategy }));
        }
        final_outbound =
            resolve_singbox_target(&settings.routing.default_outbound, &profile_refs, &empty_groups);
    } else {
        rules.push(json!({ "action": "sniff" }));
    }
    let node = singbox_outbound_with_detour_settings(profile, "proxy", None, settings)?;
    match node {
        SingboxNode::Outbound(v) => {
            let mut outs = vec![v, json!({ "type": "direct", "tag": "direct" })];
            if final_outbound == "block" {
                outs.push(json!({ "type": "block", "tag": "block" }));
            }
            root.insert("outbounds".to_string(), Value::Array(outs));
        }
        SingboxNode::Endpoint(v) => {
            root.insert("endpoints".to_string(), json!([v]));
            let mut outs = vec![json!({ "type": "direct", "tag": "direct" })];
            if final_outbound == "block" {
                outs.push(json!({ "type": "block", "tag": "block" }));
            }
            root.insert("outbounds".to_string(), Value::Array(outs));
        }
    }
    if let Some(settings) = settings
        && settings.dns.enabled
    {
        let dns_value = build_singbox_dns(settings, &mut rule_sets_builder)?;
        root.insert("dns".to_string(), dns_value);
    }
    let default_routing = RoutingSettings::default();
    let routing_ref = settings.map(|s| &s.routing).unwrap_or(&default_routing);
    let rule_sets = rule_sets_builder.into_json(routing_ref);
    apply_singbox_route(&mut root, rules, settings, final_outbound, rule_sets);
    apply_singbox_wireguard_dns(&mut root, profile, settings);
    apply_singbox_experimental_cache(&mut root, settings);
    let merged = merge_template_json(Value::Object(root), template)?;
    apply_singbox_mixin(merged, settings)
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

#[allow(dead_code)]
fn xray_stream_settings(p: &Profile) -> Result<Value, ConfigError> {
    xray_stream_settings_with_detour_settings(p, None, None)
}

#[allow(dead_code)]
fn xray_stream_settings_with_detour(
    p: &Profile,
    detour: Option<&str>,
) -> Result<Value, ConfigError> {
    xray_stream_settings_with_detour_settings(p, detour, None)
}

fn xray_stream_settings_with_detour_settings(
    p: &Profile,
    detour: Option<&str>,
    settings: Option<&Settings>,
) -> Result<Value, ConfigError> {
    let network = normalize_network(&p.network);
    let mut stream = Map::new();
    insert_str(&mut stream, "network", network.clone());
    let security = match p.tls {
        TlsMode::None => "none",
        TlsMode::Tls => "tls",
        TlsMode::Reality => "reality",
    };
    insert_str(&mut stream, "security", security);
    let user_agent = settings.and_then(|s| effective_user_agent(p, s));

    if p.tls == TlsMode::Tls {
        let mut ts = Map::new();
        if let Some(sni) = trim_opt(&p.sni) {
            insert_str(&mut ts, "serverName", sni);
        }
        if !p.alpn.is_empty() {
            ts.insert("alpn".to_string(), json!(p.alpn));
        }
        let fingerprint = match settings {
            Some(s) => effective_fingerprint(p, s, false),
            None => trim_opt(&p.fingerprint),
        };
        if let Some(fp) = fingerprint {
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
        let fp = match settings {
            Some(s) => effective_fingerprint(p, s, true)
                .unwrap_or_else(|| "chrome".to_string()),
            None => trim_opt(&p.fingerprint).unwrap_or_else(|| "chrome".to_string()),
        };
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
                    let mut headers = Map::new();
                    if let Some(host) = trim_opt(&p.host) {
                        headers.insert("Host".to_string(), json!([host]));
                    }
                    if let Some(ua) = &user_agent {
                        headers.insert("User-Agent".to_string(), json!([ua]));
                    }
                    if !headers.is_empty() {
                        request.insert("headers".to_string(), Value::Object(headers));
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
            let mut headers = Map::new();
            if let Some(host) = trim_opt(&p.host) {
                headers.insert("Host".to_string(), Value::String(host));
            }
            if let Some(ua) = &user_agent {
                headers.insert("User-Agent".to_string(), Value::String(ua.clone()));
            }
            if !headers.is_empty() {
                ws.insert("headers".to_string(), Value::Object(headers));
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
            if let Some(settings) = settings {
                let g = effective_grpc(p, settings);
                grpc.insert("idle_timeout".to_string(), json!(g.idle_timeout));
                grpc.insert(
                    "health_check_timeout".to_string(),
                    json!(g.health_check_timeout),
                );
                grpc.insert(
                    "permit_without_stream".to_string(),
                    Value::Bool(g.permit_without_stream),
                );
                grpc.insert(
                    "initial_windows_size".to_string(),
                    json!(g.initial_windows_size),
                );
                if let Some(ua) = &user_agent {
                    insert_str(&mut grpc, "user_agent", ua.clone());
                }
            }
            stream.insert("grpcSettings".to_string(), Value::Object(grpc));
        }
        "kcp" => {
            let kcp = match settings {
                Some(s) => effective_kcp(p, s).clone(),
                None => KcpSettings::default(),
            };
            stream.insert(
                "kcpSettings".to_string(),
                json!({
                    "mtu": kcp.mtu,
                    "tti": kcp.tti,
                    "uplinkCapacity": kcp.uplink_capacity,
                    "downlinkCapacity": kcp.downlink_capacity,
                    "cwndMultiplier": kcp.cwnd_multiplier,
                    "maxSendingWindow": kcp.max_sending_window,
                }),
            );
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
                let mut parsed: Value = serde_json::from_str(&extra).map_err(|e| {
                    ConfigError::InvalidProfile(format!("xhttp extra is not valid JSON: {e}"))
                })?;
                if !parsed.is_object() {
                    return Err(ConfigError::InvalidProfile(
                        "xhttp extra must be a JSON object".to_string(),
                    ));
                }
                if let Some(ua) = &user_agent
                    && let Some(obj) = parsed.as_object_mut()
                {
                    let headers = obj
                        .entry("headers".to_string())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let Some(hmap) = headers.as_object_mut()
                        && !hmap.keys().any(|k| k.eq_ignore_ascii_case("user-agent"))
                    {
                        hmap.insert("User-Agent".to_string(), Value::String(ua.clone()));
                    }
                }
                xhttp.insert("extra".to_string(), parsed);
            } else if let Some(ua) = &user_agent {
                xhttp.insert(
                    "headers".to_string(),
                    json!({ "User-Agent": ua }),
                );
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
            if let Some(ua) = &user_agent {
                hu.insert(
                    "headers".to_string(),
                    json!({ "User-Agent": ua }),
                );
            }
            stream.insert("httpupgradeSettings".to_string(), Value::Object(hu));
        }
        other => {
            return Err(ConfigError::Unsupported(format!(
                "transport '{other}' is not supported by the Xray builder"
            )));
        }
    }
    if let Some(settings) = settings {
        let frag = effective_fragment(p, settings);
        if frag.enabled {
            stream.insert(
                "finalmask".to_string(),
                json!({
                    "tcp": [fragment_mask_value(frag, p.tls == TlsMode::Reality)]
                }),
            );
        }
    }
    let mut sock = Map::new();
    if let Some(detour) = detour.map(str::trim).filter(|s| !s.is_empty()) {
        sock.insert("dialerProxy".to_string(), Value::String(detour.to_string()));
    }
    if let Some(settings) = settings {
        if detour.map(str::trim).filter(|s| !s.is_empty()).is_none()
            && should_bind_host(&p.address)
        {
            let iface = settings.bind_interface.trim();
            if !iface.is_empty() {
                sock.insert("interface".to_string(), Value::String(iface.to_string()));
            }
        }
        let dns_dial = if settings.dns.enabled {
            crate::dns::canonical_dns_strategy(&settings.dns.strategy_proxy_dial)
        } else {
            "AsIs".to_string()
        };
        let happy = effective_happy(p, settings);
        if happy.enabled && settings.ipv6_enabled {
            sock.insert(
                "domainStrategy".to_string(),
                Value::String(if dns_dial == "AsIs" {
                    "UseIP".to_string()
                } else {
                    dns_dial
                }),
            );
            sock.insert(
                "happyEyeballs".to_string(),
                json!({
                    "tryDelayMs": happy.try_delay_ms,
                    "prioritizeIPv6": happy.prioritize_ipv6,
                    "interleave": happy.interleave,
                    "maxConcurrentTry": happy.max_concurrent_try,
                }),
            );
        } else if !settings.ipv6_enabled {
            sock.insert(
                "domainStrategy".to_string(),
                Value::String("UseIPv4".to_string()),
            );
        } else if dns_dial != "AsIs" {
            sock.insert(
                "domainStrategy".to_string(),
                Value::String(dns_dial),
            );
        }
    }
    if !sock.is_empty() {
        stream.insert("sockopt".to_string(), Value::Object(sock));
    }
    Ok(Value::Object(stream))
}

fn xray_protocol_name(profile: &Profile) -> Result<&'static str, ConfigError> {
    match profile.protocol {
        Protocol::Vless => Ok("vless"),
        Protocol::Vmess => Ok("vmess"),
        Protocol::Trojan => Ok("trojan"),
        Protocol::Shadowsocks => Ok("shadowsocks"),
        Protocol::Socks => Ok("socks"),
        Protocol::Http => Ok("http"),
        other => Err(ConfigError::Unsupported(format!(
            "{} is not supported by the Xray builder",
            other.label()
        ))),
    }
}

#[allow(dead_code)]
fn xray_outbound(
    profile: &Profile,
    tag: &str,
    detour: Option<&str>,
) -> Result<Value, ConfigError> {
    xray_outbound_settings(profile, tag, detour, None)
}

fn xray_outbound_settings(
    profile: &Profile,
    tag: &str,
    detour: Option<&str>,
    settings: Option<&Settings>,
) -> Result<Value, ConfigError> {
    xray_supported(profile).map_err(ConfigError::Unsupported)?;
    let protocol = xray_protocol_name(profile)?;
    let mut out = Map::new();
    insert_str(&mut out, "tag", tag);
    insert_str(&mut out, "protocol", protocol);
    out.insert("settings".to_string(), xray_settings(profile)?);
    out.insert(
        "streamSettings".to_string(),
        xray_stream_settings_with_detour_settings(profile, detour, settings)?,
    );
    if let Some(settings) = settings {
        if detour.map(str::trim).filter(|s| !s.is_empty()).is_none()
            && should_bind_host(&profile.address)
        {
            let send_through = settings.send_through.trim();
            if send_through.parse::<std::net::Ipv4Addr>().is_ok() {
                insert_str(&mut out, "sendThrough", send_through.to_string());
            }
        }
        if settings.dns.enabled {
            let strategy = crate::dns::canonical_dns_strategy(&settings.dns.strategy_proxy);
            if strategy != "AsIs" {
                out.insert("targetStrategy".to_string(), Value::String(strategy));
            }
        }
        let mux = effective_mux(profile, settings);
        if mux.enabled
            && matches!(profile.protocol, Protocol::Vless | Protocol::Vmess)
        {
            let udp443 = match mux.xray_xudp_proxy_udp443.trim().to_ascii_lowercase().as_str() {
                "allow" | "skip" => mux.xray_xudp_proxy_udp443.trim().to_ascii_lowercase(),
                _ => "reject".to_string(),
            };
            out.insert(
                "mux".to_string(),
                json!({
                    "enabled": true,
                    "concurrency": mux.xray_concurrency,
                    "xudpConcurrency": mux.xray_xudp_concurrency,
                    "xudpProxyUDP443": udp443,
                }),
            );
        }
    }
    Ok(Value::Object(out))
}

fn xray_direct_outbound(strategy: &str) -> Value {
    let mut settings = Map::new();
    let strategy = canonical_xray_freedom_strategy(strategy);
    if strategy != "AsIs" {
        settings.insert("domainStrategy".to_string(), Value::String(strategy));
    }
    json!({
        "tag": "direct",
        "protocol": "freedom",
        "settings": Value::Object(settings)
    })
}

fn xray_block_outbound() -> Value {
    json!({
        "tag": "block",
        "protocol": "blackhole",
        "settings": {}
    })
}

fn xray_inbound_tags(settings: Option<&Settings>) -> Vec<String> {
    let mut tags = vec!["socks".to_string()];
    if let Some(settings) = settings {
        let r = &settings.routing;
        if r.second_port > 0 {
            tags.push("socks2".to_string());
        }
        if r.lan_port > 0 {
            tags.push("socks3".to_string());
        }
    }
    tags
}

fn xray_mixed_inbound(
    tag: &str,
    listen: &str,
    port: u16,
    settings: Option<&Settings>,
) -> Value {
    let mut inbound = Map::new();
    insert_str(&mut inbound, "tag", tag);
    insert_str(&mut inbound, "listen", listen);
    inbound.insert("port".to_string(), json!(port));
    insert_str(&mut inbound, "protocol", "mixed");
    inbound.insert("settings".to_string(), json!({ "udp": true }));
    if let Some(settings) = settings {
        let mut dest_override = sniff_dest_override(settings);
        let fakeip = settings.dns.enabled && settings.dns.fakeip_enabled;
        if fakeip && !dest_override.iter().any(|s| s == "fakedns") {
            dest_override.push("fakedns".to_string());
        }
        inbound.insert(
            "sniffing".to_string(),
            json!({
                "enabled": settings.sniffing.enabled || fakeip,
                "destOverride": dest_override,
                "routeOnly": settings.sniffing.route_only,
            }),
        );
    }
    Value::Object(inbound)
}

fn xray_inbounds(settings: Option<&Settings>, mixed_port: u16) -> Vec<Value> {
    let mut out = vec![xray_mixed_inbound(
        "socks",
        "127.0.0.1",
        mixed_port,
        settings,
    )];
    if let Some(settings) = settings {
        let r = &settings.routing;
        if r.second_port > 0 && r.second_port != mixed_port {
            out.push(xray_mixed_inbound(
                "socks2",
                "127.0.0.1",
                r.second_port,
                Some(settings),
            ));
        }
        if r.lan_port > 0 && r.lan_port != mixed_port && r.lan_port != r.second_port {
            out.push(xray_mixed_inbound(
                "socks3",
                "0.0.0.0",
                r.lan_port,
                Some(settings),
            ));
        }
    }
    out
}

#[derive(Debug, Clone)]
struct XrayTarget {
    outbound: String,
    is_balancer: bool,
}

fn resolve_xray_target(
    target: &str,
    outbound_refs: &HashMap<String, String>,
    group_refs: &HashMap<String, String>,
) -> XrayTarget {
    let lower = target.trim().to_ascii_lowercase();
    match lower.as_str() {
        "" | "proxy" => XrayTarget {
            outbound: "proxy".to_string(),
            is_balancer: false,
        },
        "direct" => XrayTarget {
            outbound: "direct".to_string(),
            is_balancer: false,
        },
        "block" | "reject" => XrayTarget {
            outbound: "block".to_string(),
            is_balancer: false,
        },
        other => {
            if let Some(tag) = group_refs.get(other) {
                XrayTarget {
                    outbound: tag.clone(),
                    is_balancer: true,
                }
            } else if let Some(tag) = outbound_refs.get(other) {
                XrayTarget {
                    outbound: tag.clone(),
                    is_balancer: false,
                }
            } else {
                XrayTarget {
                    outbound: "proxy".to_string(),
                    is_balancer: false,
                }
            }
        }
    }
}

fn build_xray_rule(
    r: &RoutingRule,
    outbound_refs: &HashMap<String, String>,
    group_refs: &HashMap<String, String>,
) -> Option<(Value, XrayTarget)> {
    if !r.enabled || r.rule_type == RuleType::Dns {
        return None;
    }
    let mut m = Map::new();
    m.insert("type".to_string(), Value::String("field".to_string()));
    let mut domains: Vec<String> = Vec::new();
    for d in &r.domain_full {
        domains.push(format!("full:{d}"));
    }
    for d in &r.domain_suffix {
        domains.push(format!("domain:{d}"));
    }
    for d in &r.domain_keyword {
        domains.push(format!("keyword:{d}"));
    }
    for d in &r.domain_regex {
        domains.push(format!("regexp:{d}"));
    }
    for d in &r.geosite {
        let d = d.trim();
        if d.starts_with("geosite:") {
            domains.push(d.to_string());
        } else {
            domains.push(format!("geosite:{d}"));
        }
    }
    if !domains.is_empty() {
        m.insert("domain".to_string(), json!(domains));
    }
    let mut ips: Vec<String> = Vec::new();
    for ip in &r.ip_cidr {
        ips.push(ip.clone());
    }
    for g in &r.geoip {
        let g = g.trim();
        if g.starts_with("geoip:") {
            ips.push(g.to_string());
        } else {
            ips.push(format!("geoip:{g}"));
        }
    }
    for e in &r.ip_ext {
        let e = e.trim();
        if e.starts_with("ext:") {
            ips.push(e.to_string());
        } else {
            ips.push(format!("ext:{e}"));
        }
    }
    if !ips.is_empty() {
        m.insert("ip".to_string(), json!(ips));
    }
    if let Some(ports) = port_entries_xray(&r.ports) {
        m.insert("port".to_string(), Value::String(ports));
    }
    if let Some(ports) = port_entries_xray(&r.source_ports) {
        m.insert("sourcePort".to_string(), Value::String(ports));
    }
    let network = normalize_rule_network(&r.network);
    if !network.is_empty() {
        m.insert("network".to_string(), Value::String(network));
    }
    if !r.protocol.is_empty() {
        m.insert("protocol".to_string(), json!(r.protocol));
    }
    if !r.inbound_tags.is_empty() {
        m.insert("inboundTag".to_string(), json!(r.inbound_tags));
    }
    if !r.source_ip.is_empty() {
        m.insert("source".to_string(), json!(r.source_ip));
    }
    let target = resolve_xray_target(&r.outbound, outbound_refs, group_refs);
    if target.is_balancer {
        m.insert("balancerTag".to_string(), Value::String(target.outbound.clone()));
    } else {
        m.insert("outboundTag".to_string(), Value::String(target.outbound.clone()));
    }
    Some((Value::Object(m), target))
}

fn load_custom_xray_rules(
    path: &str,
    outbound_refs: &HashMap<String, String>,
    group_refs: &HashMap<String, String>,
) -> Vec<(Value, XrayTarget)> {
    let path = path.trim();
    if path.is_empty() {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let arr = if let Some(a) = value.as_array() {
        a.clone()
    } else if let Some(a) = value.get("rules").and_then(Value::as_array) {
        a.clone()
    } else if value.is_object() {
        vec![value]
    } else {
        Vec::new()
    };
    let looks_like_model = arr.iter().any(|v| {
        v.get("rule_type").is_some()
            || (v.get("outbound").is_some()
                && v.get("outboundTag").is_none()
                && v.get("value").is_none())
    });
    if looks_like_model {
        let Ok(rules) = serde_json::from_value::<Vec<RoutingRule>>(Value::Array(arr)) else {
            return Vec::new();
        };
        return rules
            .iter()
            .filter_map(|r| build_xray_rule(r, outbound_refs, group_refs))
            .collect();
    }
    arr.into_iter()
        .filter_map(|rule| {
            let outbound = rule
                .get("outboundTag")
                .and_then(Value::as_str)
                .map(str::to_string);
            let balancer = rule
                .get("balancerTag")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(outbound) = outbound {
                Some((
                    rule,
                    XrayTarget {
                        outbound,
                        is_balancer: false,
                    },
                ))
            } else if let Some(tag) = balancer {
                Some((
                    rule,
                    XrayTarget {
                        outbound: tag,
                        is_balancer: true,
                    },
                ))
            } else {
                None
            }
        })
        .collect()
}

fn find_xray_ref<'a>(profiles: &'a [Profile], reference: &str) -> Option<&'a Profile> {
    let needle = reference.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    profiles.iter().find(|p| {
        let computed = if p.id.trim().is_empty() {
            p.compute_id()
        } else {
            p.id.trim().to_string()
        };
        computed.eq_ignore_ascii_case(&needle)
            || p.id.trim().eq_ignore_ascii_case(&needle)
            || p.remarks.trim().to_lowercase() == needle
    })
}

fn apply_xray_final_fragment(outbounds: &mut Vec<Value>, fragment: &FragmentSettings) {
    let mut wrapped = Vec::with_capacity(outbounds.len() * 2);
    for mut ob in outbounds.drain(..) {
        let protocol = ob
            .get("protocol")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let Some(tag) = ob
            .get("tag")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            wrapped.push(ob);
            continue;
        };
        if matches!(
            protocol.as_str(),
            "freedom" | "blackhole" | "dns" | "loopback"
        ) || tag == "direct"
        {
            wrapped.push(ob);
            continue;
        }
        let after_tag = format!("fragment-{tag}");
        let freedom = json!({
            "tag": tag,
            "protocol": "freedom",
            "settings": {},
            "streamSettings": {
                "finalmask": {
                    "tcp": [fragment_mask_value(fragment, false)]
                },
                "sockopt": {
                    "dialerProxy": after_tag
                }
            }
        });
        if let Some(obj) = ob.as_object_mut() {
            obj.insert("tag".to_string(), Value::String(after_tag));
        }
        wrapped.push(freedom);
        wrapped.push(ob);
    }
    *outbounds = wrapped;
}

/// Build an Xray config with chain (`dialerProxy`/detour), policy-group
/// balancers and an optional full-config JSON template. `all_profiles` is used
/// to resolve chain and group references; `profile` is the active outbound
/// tagged `proxy`.
pub fn build_xray_config(
    profile: &Profile,
    all_profiles: &[Profile],
    groups: &[PolicyGroup],
    opts: &SingleOptions,
    template: Option<&str>,
) -> Result<Value, ConfigError> {
    build_xray_config_inner(profile, all_profiles, groups, opts, template, None)
}

/// Xray config builder applying connection/tuning `settings`.
pub fn build_xray_config_with_settings(
    profile: &Profile,
    all_profiles: &[Profile],
    groups: &[PolicyGroup],
    opts: &SingleOptions,
    template: Option<&str>,
    settings: &Settings,
) -> Result<Value, ConfigError> {
    build_xray_config_inner(profile, all_profiles, groups, opts, template, Some(settings))
}

fn build_xray_config_inner(
    profile: &Profile,
    all_profiles: &[Profile],
    groups: &[PolicyGroup],
    opts: &SingleOptions,
    template: Option<&str>,
    settings: Option<&Settings>,
) -> Result<Value, ConfigError> {
    xray_supported(profile).map_err(ConfigError::Unsupported)?;

    // ---- Chain (active + detour targets, acyclic, max 16) ----------------
    let mut chain: Vec<&Profile> = vec![profile];
    let mut chain_tags: Vec<String> = vec!["proxy".to_string()];
    let mut used_tags: HashSet<String> = ["proxy", "direct"].into_iter().map(str::to_string).collect();
    loop {
        if chain.len() >= 16 {
            break;
        }
        let Some(last) = chain.last().copied() else {
            break;
        };
        let Some(reference) = profile_detour_ref(last) else {
            break;
        };
        let Some(target) = find_xray_ref(all_profiles, reference).or_else(|| {
            // The active profile may not be present in all_profiles.
            let active_matches = {
                let computed = if profile.id.trim().is_empty() {
                    profile.compute_id()
                } else {
                    profile.id.trim().to_string()
                };
                computed.eq_ignore_ascii_case(reference.trim())
                    || profile.remarks.trim().eq_ignore_ascii_case(reference.trim())
            };
            active_matches.then_some(profile)
        }) else {
            break;
        };
        // Cycle or duplicate check.
        if chain.iter().any(|p| {
            let a = if p.id.trim().is_empty() { p.compute_id() } else { p.id.trim().to_string() };
            let b = if target.id.trim().is_empty() { target.compute_id() } else { target.id.trim().to_string() };
            a == b
        }) {
            break;
        }
        if xray_supported(target).is_err() {
            break;
        }
        let base = if target.id.trim().is_empty() {
            target.compute_id()
        } else {
            target.id.trim().to_string()
        };
        let mut tag = base.clone();
        let mut n = 2usize;
        while used_tags.contains(&tag) {
            tag = format!("{base}-{n}");
            n += 1;
        }
        used_tags.insert(tag.clone());
        chain.push(target);
        chain_tags.push(tag);
    }

    let mut outbounds: Vec<Value> = Vec::new();
    for i in 0..chain.len() {
        let detour_tag = if i + 1 < chain.len() {
            Some(chain_tags[i + 1].as_str())
        } else {
            None
        };
        outbounds.push(xray_outbound_settings(
            chain[i],
            &chain_tags[i],
            detour_tag,
            settings,
        )?);
    }

    // ---- Policy-group member outbounds + balancers -----------------------
    let mut outbound_tag_by_ref: HashMap<String, String> = HashMap::new();
    for editor in [profile] {
        for key in [editor.id.trim(), editor.remarks.trim()] {
            if !key.is_empty() {
                outbound_tag_by_ref
                    .entry(key.to_lowercase())
                    .or_insert_with(|| "proxy".to_string());
            }
        }
    }
    for (i, target) in chain.iter().enumerate().skip(1) {
        for key in [target.id.trim(), target.remarks.trim()] {
            if !key.is_empty() {
                outbound_tag_by_ref
                    .entry(key.to_lowercase())
                    .or_insert_with(|| chain_tags[i].clone());
            }
        }
    }
    // Include every Xray-supported profile referenced by an enabled group.
    for group in groups.iter().filter(|g| g.enabled) {
        for member in &group.members {
            let lower = member.trim().to_lowercase();
            if lower.is_empty() || lower == "direct" || outbound_tag_by_ref.contains_key(&lower) {
                continue;
            }
            let Some(target) = find_xray_ref(all_profiles, member) else {
                continue;
            };
            if xray_supported(target).is_err() {
                continue;
            }
            let base = if target.id.trim().is_empty() {
                target.compute_id()
            } else {
                target.id.trim().to_string()
            };
            let mut tag = base.clone();
            let mut n = 2usize;
            while used_tags.contains(&tag) {
                tag = format!("{base}-{n}");
                n += 1;
            }
            used_tags.insert(tag.clone());
            outbounds.push(xray_outbound_settings(target, &tag, None, settings)?);
            for key in [
                target.id.trim(),
                target.remarks.trim(),
                base.as_str(),
                tag.as_str(),
            ] {
                if !key.is_empty() {
                    outbound_tag_by_ref
                        .entry(key.to_lowercase())
                        .or_insert_with(|| tag.clone());
                }
            }
        }
    }

    let mut balancers: Vec<Value> = Vec::new();
    let mut group_tags_in_order: Vec<String> = Vec::new();
    for group in groups.iter().filter(|g| g.enabled) {
        if group.members.is_empty() {
            continue;
        }
        let tag = group.outbound_tag();
        let mut selectors: Vec<String> = Vec::new();
        for member in &group.members {
            let lower = member.trim().to_lowercase();
            let resolved = if lower == "direct" {
                Some("direct".to_string())
            } else {
                outbound_tag_by_ref.get(&lower).cloned()
            };
            if let Some(t) = resolved
                && !selectors.contains(&t)
            {
                selectors.push(t);
            }
        }
        if selectors.is_empty() {
            continue;
        }
        // Xray 26's leastPing/leastLoad strategies require an observatory;
        // random/roundRobin work without extra dependencies.
        let strategy = match group.kind {
            PolicyGroupKind::Selector
            | PolicyGroupKind::UrlTest
            | PolicyGroupKind::Fallback => "random",
            PolicyGroupKind::LoadBalance => "roundRobin",
        };
        balancers.push(json!({
            "tag": tag,
            "selector": selectors,
            "strategy": { "type": strategy }
        }));
        group_tags_in_order.push(tag);
    }
    let mut needs_direct = balancers
        .iter()
        .any(|b| b["selector"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some("direct"))));
    let mut needs_block = false;

    let mut group_refs: HashMap<String, String> = HashMap::new();
    for group in groups.iter().filter(|g| g.enabled) {
        let tag = group.outbound_tag();
        if !group_tags_in_order.contains(&tag) {
            continue;
        }
        for key in [group.id.trim(), group.name.trim()] {
            let key = key.to_lowercase();
            if !key.is_empty() {
                group_refs.entry(key).or_insert_with(|| tag.clone());
            }
        }
        let key = tag.to_lowercase();
        group_refs.entry(key).or_insert_with(|| tag.clone());
    }

    let inbound_tags = xray_inbound_tags(settings);
    let mut routing_rules: Vec<Value> = Vec::new();
    let mut routing = Map::new();
    if let Some(settings) = settings {
        let r = &settings.routing;
        if settings.tun.enabled {
            let icmp = crate::tun::canonical_icmp_policy(&settings.tun.icmp_policy);
            match icmp.as_str() {
                "direct" => {
                    needs_direct = true;
                    routing_rules.push(json!({
                        "type": "field",
                        "protocol": ["icmp"],
                        "outboundTag": "direct"
                    }));
                }
                "block" => {
                    needs_block = true;
                    routing_rules.push(json!({
                        "type": "field",
                        "protocol": ["icmp"],
                        "outboundTag": "block"
                    }));
                }
                "proxy" => {
                    routing_rules.push(json!({
                        "type": "field",
                        "protocol": ["icmp"],
                        "outboundTag": "proxy"
                    }));
                }
                _ => {}
            }
        }
        for rule in &r.rules {
            if let Some((rule_value, target)) =
                build_xray_rule(rule, &outbound_tag_by_ref, &group_refs)
            {
                if !target.is_balancer {
                    if target.outbound == "direct" {
                        needs_direct = true;
                    } else if target.outbound == "block" {
                        needs_block = true;
                    }
                }
                routing_rules.push(rule_value);
            }
        }
        for (rule_value, target) in
            load_custom_xray_rules(&r.custom_ruleset_path_xray, &outbound_tag_by_ref, &group_refs)
        {
            if !target.is_balancer {
                if target.outbound == "direct" {
                    needs_direct = true;
                } else if target.outbound == "block" {
                    needs_block = true;
                }
            }
            routing_rules.push(rule_value);
        }
        let custom_active = r.has_rules()
            || !r.custom_ruleset_path_xray.trim().is_empty()
            || r.default_outbound.trim().to_ascii_lowercase() != "proxy";
        if settings.bypass_lan && custom_active {
            routing_rules.push(json!({
                "type": "field",
                "ip": [
                    "127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12",
                    "192.168.0.0/16", "169.254.0.0/16",
                    "::1/128", "fc00::/7", "fe80::/10"
                ],
                "outboundTag": "direct"
            }));
            needs_direct = true;
        }
        if let Some(first) = group_tags_in_order.first() {
            routing_rules.push(json!({
                "type": "field",
                "inboundTag": inbound_tags,
                "balancerTag": first
            }));
        }
        let default_target = resolve_xray_target(&r.default_outbound, &outbound_tag_by_ref, &group_refs);
        if !(default_target.outbound == "proxy" && !default_target.is_balancer) {
            let mut rule = Map::new();
            rule.insert("type".to_string(), Value::String("field".to_string()));
            rule.insert("inboundTag".to_string(), json!(inbound_tags));
            if default_target.is_balancer {
                rule.insert(
                    "balancerTag".to_string(),
                    Value::String(default_target.outbound.clone()),
                );
            } else {
                rule.insert(
                    "outboundTag".to_string(),
                    Value::String(default_target.outbound.clone()),
                );
            }
            routing_rules.push(Value::Object(rule));
            if !default_target.is_balancer {
                if default_target.outbound == "direct" {
                    needs_direct = true;
                } else if default_target.outbound == "block" {
                    needs_block = true;
                }
            }
        }
        routing.insert(
            "domainStrategy".to_string(),
            Value::String(canonical_xray_routing_strategy(
                &r.routing_domain_strategy_xray,
            )),
        );
    } else if let Some(first) = group_tags_in_order.first() {
        routing_rules.push(json!({
            "type": "field",
            "inboundTag": inbound_tags,
            "balancerTag": first
        }));
    }

    let mut xray_dns_build: Option<XrayDnsBuild> = None;
    if let Some(settings) = settings
        && let Some(built) = build_xray_dns(settings, &outbound_tag_by_ref, &group_refs)?
    {
        needs_direct |= built.needs_direct;
        needs_block |= built.needs_block;
        let mut dns_rules = built.routing_rules.clone();
        dns_rules.extend(routing_rules);
        routing_rules = dns_rules;
        xray_dns_build = Some(built);
    }

    let freedom_strategy = settings
        .map(|s| {
            if s.dns.enabled {
                let strategy = crate::dns::canonical_dns_strategy(&s.dns.strategy_freedom);
                if strategy != "AsIs" {
                    return strategy;
                }
            }
            s.routing.freedom_domain_strategy_xray.clone()
        })
        .unwrap_or_else(|| "AsIs".to_string());
    if needs_direct {
        outbounds.push(xray_direct_outbound(&freedom_strategy));
    }
    if needs_block {
        outbounds.push(xray_block_outbound());
    }

    if let Some(settings) = settings
        && settings.fragment.final_split
    {
        apply_xray_final_fragment(&mut outbounds, &settings.fragment);
    }

    let mut root = Map::new();
    let xr_log_level = settings
        .map(|s| xray_log_level(&s.log.level))
        .unwrap_or("warning");
    root.insert("log".to_string(), json!({ "loglevel": xr_log_level }));
    root.insert(
        "inbounds".to_string(),
        Value::Array(xray_inbounds(settings, opts.mixed_port)),
    );
    root.insert("outbounds".to_string(), Value::Array(outbounds));
    if let Some(built) = xray_dns_build {
        root.insert("dns".to_string(), built.dns);
        if let Some(fakedns) = built.fakedns {
            root.insert("fakedns".to_string(), fakedns);
        }
    }
    if settings.is_some() || !balancers.is_empty() || !routing_rules.is_empty() {
        if !balancers.is_empty() {
            routing.insert("balancers".to_string(), Value::Array(balancers));
        }
        if !routing_rules.is_empty() {
            routing.insert("rules".to_string(), Value::Array(routing_rules));
        }
        root.insert("routing".to_string(), Value::Object(routing));
    }
    merge_template_json(Value::Object(root), template)
}

/// Build a single-profile Xray config: mixed inbound + one `proxy` outbound.
pub fn build_xray_single(profile: &Profile, opts: &SingleOptions) -> Result<Value, ConfigError> {
    build_xray_single_with_template(profile, opts, None)
}

/// Single-profile Xray config with an optional full-config JSON template.
pub fn build_xray_single_with_template(
    profile: &Profile,
    opts: &SingleOptions,
    template: Option<&str>,
) -> Result<Value, ConfigError> {
    build_xray_config(profile, std::slice::from_ref(profile), &[], opts, template)
}

/// Single-profile Xray config applying tuning `settings`.
pub fn build_xray_single_with_settings(
    profile: &Profile,
    opts: &SingleOptions,
    template: Option<&str>,
    settings: &Settings,
) -> Result<Value, ConfigError> {
    build_xray_config_with_settings(
        profile,
        std::slice::from_ref(profile),
        &[],
        opts,
        template,
        settings,
    )
}

/// Resolve a profile's server domain to an IP at import time, keeping the
/// original domain in SNI/Host where the transport needs it (v2rayN pre-resolve).
/// Returns true when the profile address was replaced.
pub fn pre_resolve_server_domain(profile: &mut Profile) -> bool {
    use std::net::ToSocketAddrs;
    let original = profile.address.trim().to_string();
    if original.is_empty() || profile.port == 0 || original.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    if original.contains(':') && !original.contains('.') {
        // IPv6 literal (or bracketed); already an address.
        return false;
    }
    let addrs: Vec<std::net::SocketAddr> = match (original.as_str(), profile.port).to_socket_addrs() {
        Ok(iter) => iter.collect(),
        Err(_) => return false,
    };
    let Some(ip) = addrs
        .iter()
        .find(|a| a.is_ipv4())
        .map(|a| a.ip())
        .or_else(|| addrs.first().map(|a| a.ip()))
    else {
        return false;
    };
    if ip.to_string() == original {
        return false;
    }
    if profile.sni.as_deref().map(str::trim).unwrap_or("").is_empty()
        && profile.tls != TlsMode::None
    {
        profile.sni = Some(original.clone());
    }
    let network = normalize_network(&profile.network);
    let needs_host = matches!(
        network.as_str(),
        "ws" | "http" | "httpupgrade" | "xhttp" | "grpc"
    ) || profile
        .header_type
        .as_deref()
        .is_some_and(|h| h.eq_ignore_ascii_case("http"));
    if needs_host && profile.host.as_deref().map(str::trim).unwrap_or("").is_empty() {
        profile.host = Some(original);
    }
    profile.address = ip.to_string();
    true
}

// ---------------------------------------------------------------------------
// Custom config profiles

fn ensure_custom_mixed_inbound(
    config: &mut Value,
    core: CoreChoice,
    mixed_port: u16,
) -> Result<(), ConfigError> {
    let obj = config
        .as_object_mut()
        .ok_or_else(|| ConfigError::InvalidProfile("custom config must be a JSON object".into()))?;
    let inbounds = obj
        .entry("inbounds".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !inbounds.is_array() {
        return Err(ConfigError::InvalidProfile(
            "custom config `inbounds` must be an array".to_string(),
        ));
    }
    let arr = inbounds.as_array_mut().expect("inbounds array");
    let port_matches = |item: &Value| -> bool {
        match core {
            CoreChoice::Xray => item
                .get("port")
                .and_then(Value::as_u64)
                .is_some_and(|p| p == mixed_port as u64),
            _ => item
                .get("listen_port")
                .or_else(|| item.get("port"))
                .and_then(Value::as_u64)
                .is_some_and(|p| p == mixed_port as u64),
        }
    };
    if arr.iter().any(port_matches) {
        return Ok(());
    }
    let used_tags: HashSet<String> = arr
        .iter()
        .filter_map(|i| i.get("tag").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut tag = "bifrost-mixed-in".to_string();
    while used_tags.contains(&tag) {
        tag.push_str("-2");
    }
    let inbound = match core {
        CoreChoice::Xray => json!({
            "tag": tag,
            "listen": "127.0.0.1",
            "port": mixed_port,
            "protocol": "mixed",
            "settings": { "udp": true }
        }),
        _ => json!({
            "type": "mixed",
            "tag": tag,
            "listen": "127.0.0.1",
            "listen_port": mixed_port
        }),
    };
    arr.push(inbound);
    Ok(())
}

/// Prepare a custom full config for running on `core`: parses JSON, merges an
/// optional template, and ensures a local mixed inbound listens on `mixed_port`.
pub fn build_custom_runtime_config(
    profile: &Profile,
    core: CoreChoice,
    mixed_port: u16,
    template: Option<&str>,
) -> Result<Value, ConfigError> {
    let raw = profile
        .raw_config
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ConfigError::InvalidProfile("custom profile has no raw config".into()))?;
    let value = parse_custom_config_value(raw)?;
    let mut merged = merge_template_json(value, template)?;
    ensure_custom_mixed_inbound(&mut merged, core, mixed_port)?;
    Ok(merged)
}

/// Validate a raw custom config string for an optional core hint and return
/// the concrete core that should run it.
pub fn validate_custom_config(raw: &str, core_hint: Option<CoreChoice>) -> Result<CoreChoice, ConfigError> {
    let value = parse_custom_config_value(raw)?;
    if let Some(choice) = core_hint.filter(|c| !c.is_auto()) {
        return Ok(choice);
    }
    detect_config_core_value(&value).map_err(ConfigError::InvalidProfile)
}

/// Build a `Protocol::Custom` profile from a full raw config, deriving display
/// address/port when possible.
pub fn profile_from_custom_config(
    raw: &str,
    remarks: &str,
    core_hint: Option<CoreChoice>,
) -> Result<Profile, ConfigError> {
    let trimmed = raw.trim().to_string();
    let value = parse_custom_config_value(&trimmed)?;
    let core = match core_hint.filter(|c| !c.is_auto()) {
        Some(choice) => choice,
        None => detect_config_core_value(&value).map_err(ConfigError::InvalidProfile)?,
    };
    let (address, port) = derive_config_endpoint(&value, core);
    let display = remarks.trim();
    let mut profile = Profile {
        protocol: Protocol::Custom,
        address,
        port,
        remarks: if display.is_empty() {
            "Custom config".to_string()
        } else {
            display.to_string()
        },
        raw_config: Some(trimmed),
        core_choice: core_hint.filter(|c| !c.is_auto()),
        ..Profile::default()
    };
    profile.added_at = crate::model::now_unix();
    profile.assign_id();
    Ok(profile)
}

fn derive_config_endpoint(value: &Value, core: CoreChoice) -> (String, u16) {
    match core {
        CoreChoice::Xray => {
            if let Some(outbounds) = value.get("outbounds").and_then(Value::as_array) {
                for out in outbounds {
                    let settings = out.get("settings");
                    if let Some(v) = settings
                        .and_then(|s| s.get("vnext"))
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                    {
                        let addr = v.get("address").and_then(Value::as_str).unwrap_or("");
                        let port = v
                            .get("port")
                            .and_then(Value::as_u64)
                            .and_then(|p| u16::try_from(p).ok())
                            .unwrap_or(443);
                        if !addr.trim().is_empty() {
                            return (addr.trim().to_string(), port);
                        }
                    }
                    if let Some(v) = settings
                        .and_then(|s| s.get("servers"))
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                    {
                        let addr = v.get("address").and_then(Value::as_str).unwrap_or("");
                        let port = v
                            .get("port")
                            .and_then(Value::as_u64)
                            .and_then(|p| u16::try_from(p).ok())
                            .unwrap_or(443);
                        if !addr.trim().is_empty() {
                            return (addr.trim().to_string(), port);
                        }
                    }
                }
            }
        }
        _ => {
            if let Some(outbounds) = value.get("outbounds").and_then(Value::as_array) {
                for out in outbounds {
                    if let Some(addr) = out.get("server").and_then(Value::as_str)
                        && !addr.trim().is_empty()
                    {
                        let port = out
                            .get("server_port")
                            .or_else(|| out.get("port"))
                            .and_then(Value::as_u64)
                            .and_then(|p| u16::try_from(p).ok())
                            .unwrap_or(443);
                        return (addr.trim().to_string(), port);
                    }
                    if let Some(peer) = out
                        .get("peers")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                    {
                        let addr = peer.get("address").and_then(Value::as_str).unwrap_or("");
                        if !addr.trim().is_empty() {
                            let port = peer
                                .get("port")
                                .and_then(Value::as_u64)
                                .and_then(|p| u16::try_from(p).ok())
                                .unwrap_or(51820);
                            return (addr.trim().to_string(), port);
                        }
                    }
                }
            }
        }
    }
    ("custom-config".to_string(), 443)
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

        // Naive proxy is supported by sing-box (with_naive_outbound).
        let mut naive = base(Protocol::Naive);
        naive.username = Some("u".into());
        naive.password = Some("p".into());
        assert!(sing_box_supported(&naive).is_ok());
        assert!(xray_supported(&naive).is_err());
        assert!(!xray_required(&naive));
        assert!(is_connectable(&naive));
        let mut naive_quic = naive.clone();
        naive_quic.network = "quic".into();
        assert!(sing_box_supported(&naive_quic).is_ok());
        let mut naive_bad = naive.clone();
        naive_bad.tls = TlsMode::Reality;
        assert!(sing_box_supported(&naive_bad).is_err());
        let mut naive_bad_net = naive.clone();
        naive_bad_net.network = "ws".into();
        assert!(sing_box_supported(&naive_bad_net).is_err());

        // Unsupported everywhere.
        for proto in [
            Protocol::ShadowsocksR,
            Protocol::Hysteria,
            Protocol::Masque,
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
                "core validation failed for {name}: {}\n{}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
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
    fn naive_outbound_config_and_support() {
        let mut p = base(Protocol::Naive);
        p.username = Some("u".into());
        p.password = Some("p".into());
        p.sni = Some("naive.example.net".into());
        p.allow_insecure = true; // unsupported by sing-box naive, omitted
        let out = match singbox_outbound(&p, "n").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!("expected outbound"),
        };
        assert_eq!(out["type"], "naive");
        assert_eq!(out["server"], "node.example.net");
        assert_eq!(out["server_port"], 443);
        assert_eq!(out["username"], "u");
        assert_eq!(out["password"], "p");
        assert_eq!(out["tls"]["enabled"], true);
        assert_eq!(out["tls"]["server_name"], "naive.example.net");
        assert!(out.get("quic").is_none());
        assert!(out["tls"].get("insecure").is_none());
        let cfg = build_singbox_single(&p, &SingleOptions::default()).unwrap();
        assert!(validate_singbox("naive", &cfg));

        let mut q = p.clone();
        q.network = "quic".into();
        let out = match singbox_outbound(&q, "nq").unwrap() {
            SingboxNode::Outbound(v) => v,
            _ => panic!("expected outbound"),
        };
        assert_eq!(out["quic"], true);
        let cfg = build_singbox_single(&q, &SingleOptions::default()).unwrap();
        assert!(validate_singbox("naive-quic", &cfg));
    }

    #[test]
    fn template_merge_and_custom_config_validation() {
        let merged = merge_template_json(
            json!({"log":{"level":"warn"},"route":{"final":"proxy"},"outbounds":[{"type":"direct"}]}),
            Some(r#"{"log":{"level":"debug"},"dns":{"servers":[]},"route":{"final":"proxy","rules":[{"action":"sniff"}]}}"#),
        )
        .unwrap();
        assert_eq!(merged["log"]["level"], "debug");
        assert_eq!(merged["dns"]["servers"], json!([]));
        assert_eq!(merged["route"]["rules"][0]["action"], "sniff");
        assert_eq!(merged["route"]["final"], "proxy");
        assert!(merge_template_json(json!({}), Some("[1]" )).is_err());
        assert!(merge_template_json(json!({}), Some("{bad" )).is_err());

        let sing_cfg = json!({
            "outbounds":[{"type":"socks","tag":"proxy","server":"203.0.113.9","server_port":1080}]
        });
        assert_eq!(
            detect_config_core_value(&sing_cfg).unwrap(),
            CoreChoice::SingBox
        );
        let xray_cfg = json!({
            "outbounds":[{"protocol":"socks","settings":{"servers":[{"address":"203.0.113.9","port":1080}]}}]
        });
        assert_eq!(
            detect_config_core_value(&xray_cfg).unwrap(),
            CoreChoice::Xray
        );
        assert!(detect_config_core_value(&json!({"route":{},"routing":{}})).is_err());

        let raw = serde_json::to_string(&sing_cfg).unwrap();
        let profile =
            profile_from_custom_config(&raw, "Custom Socks", None).unwrap();
        assert_eq!(profile.protocol, Protocol::Custom);
        assert_eq!(profile.address, "203.0.113.9");
        assert_eq!(profile.port, 1080);
        assert!(is_connectable(&profile));
        assert!(resolve_profile_core(&profile, &Settings::default()).is_ok());
        let runtime = build_custom_runtime_config(
            &profile,
            CoreChoice::SingBox,
            23456,
            None,
        )
        .unwrap();
        let inbounds = runtime["inbounds"].as_array().unwrap();
        assert!(inbounds.iter().any(|i| i["listen_port"] == 23456));
        assert!(validate_singbox("custom-singbox", &runtime));

        let xraw = serde_json::to_string(&xray_cfg).unwrap();
        let xprofile = profile_from_custom_config(&xraw, "Custom Xray", None).unwrap();
        assert_eq!(
            resolve_profile_core(&xprofile, &Settings::default()).unwrap(),
            CoreChoice::Xray
        );
        let xruntime =
            build_custom_runtime_config(&xprofile, CoreChoice::Xray, 23457, None).unwrap();
        assert!(
            xruntime["inbounds"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["port"] == 23457 && i["protocol"] == "mixed")
        );
        assert!(validate_xray("custom-xray", &xruntime));
    }

    #[test]
    fn core_resolution_respects_profile_and_settings_mapping() {
        let settings = Settings::default();
        let p = vless();
        assert_eq!(
            resolve_profile_core(&p, &settings).unwrap(),
            CoreChoice::SingBox
        );

        let mut mapped = settings.clone();
        mapped.set_core_for("vless", CoreChoice::Xray);
        assert_eq!(
            resolve_profile_core(&p, &mapped).unwrap(),
            CoreChoice::Xray
        );
        // Per-profile override wins over protocol map.
        let mut override_p = p.clone();
        override_p.core_choice = Some(CoreChoice::SingBox);
        assert_eq!(
            resolve_profile_core(&override_p, &mapped).unwrap(),
            CoreChoice::SingBox
        );
        // Mapping to an unsupported core is an explicit error.
        let mut hy = hysteria2();
        hy.id = "hy".into();
        assert!(resolve_profile_core(&hy, &mapped).is_ok());
        let mut hy_map = settings.clone();
        hy_map.set_core_for("hy2", CoreChoice::Xray);
        assert!(resolve_profile_core(&hy, &hy_map).is_err());
        assert!(!is_connectable_with(&hy, &hy_map));

        // Profile mapping xhttp (only Xray supports) to sing-box fails.
        let mut xhttp = vless();
        xhttp.network = "xhttp".into();
        let mut bad = settings.clone();
        bad.set_core_for("vless", CoreChoice::SingBox);
        assert!(resolve_profile_core(&xhttp, &bad).is_err());
        assert!(resolve_profile_core(&xhttp, &settings).is_ok());
    }

    #[test]
    fn policy_groups_and_chain_generate_valid_singbox_and_xray() {
        let mut a = vless();
        a.id = "p-a".into();
        a.remarks = "Node A".into();
        let mut b = vless();
        b.id = "p-b".into();
        b.remarks = "Node B".into();
        b.network = "ws".into();
        b.tls = TlsMode::Tls;
        b.sni = Some("ws.example.net".into());
        let mut c = vless();
        c.id = "p-c".into();
        c.remarks = "Node C".into();
        c.detour = Some("p-b".into());
        let profiles = vec![a, b, c];

        let selector = PolicyGroup::new(
            "Manual",
            PolicyGroupKind::Selector,
            vec!["p-a".into(), "Node B".into()],
        );
        let url_test = PolicyGroup::new(
            "Auto",
            PolicyGroupKind::UrlTest,
            vec!["p-a".into(), "p-b".into()],
        );
        let fallback = PolicyGroup::new(
            "Backup",
            PolicyGroupKind::Fallback,
            vec!["p-a".into(), "p-b".into()],
        );
        let balance = PolicyGroup::new(
            "Spread",
            PolicyGroupKind::LoadBalance,
            vec!["p-a".into(), "p-b".into()],
        );
        let groups = vec![selector, url_test, fallback, balance];
        let opts = PoolOptions {
            mixed_port: 22808,
            api_port: 22809,
            active_tag: Some("p-c"),
            bypass_lan: true,
        };
        let cfg = build_singbox_pool_with_groups(
            &profiles,
            &groups,
            &opts,
            Some(r#"{"log":{"level":"debug"}}"#),
        )
        .unwrap();
        assert_eq!(cfg["log"]["level"], "debug");
        let outs = cfg["outbounds"].as_array().unwrap();
        let c_out = outs.iter().find(|o| o["tag"] == "p-c").unwrap();
        assert_eq!(c_out["detour"], "p-b");
        let manual = outs.iter().find(|o| o["type"] == "selector" && o["tag"] != "proxy").unwrap();
        assert!(manual["outbounds"].as_array().unwrap().contains(&json!("p-b")));
        let auto = outs.iter().find(|o| o["type"] == "urltest").unwrap();
        assert_eq!(auto["url"], DEFAULT_GROUP_TEST_URL);
        assert_eq!(auto["outbounds"], json!(["p-a", "p-b"]));
        // Top selector includes both nodes and policy groups.
        let top = &outs[0];
        assert_eq!(top["tag"], "proxy");
        assert_eq!(top["default"], "p-c");
        let top_tags = top["outbounds"].as_array().unwrap();
        assert!(top_tags.contains(&json!("p-a")));
        assert!(top_tags.contains(&json!(auto["tag"])));
        assert!(validate_singbox("pool-groups-chain", &cfg));

        let xcfg = build_xray_config(
            &profiles[2],
            &profiles,
            &groups,
            &SingleOptions { mixed_port: 22810 },
            None,
        )
        .unwrap();
        let xouts = xcfg["outbounds"].as_array().unwrap();
        let active = xouts.iter().find(|o| o["tag"] == "proxy").unwrap();
        assert_eq!(active["streamSettings"]["sockopt"]["dialerProxy"], "p-b");
        assert!(xouts.iter().any(|o| o["tag"] == "p-b"));
        let balancers = xcfg["routing"]["balancers"].as_array().unwrap();
        assert_eq!(balancers.len(), groups.len());
        assert_eq!(
            xcfg["routing"]["rules"][0]["balancerTag"],
            json!(groups[0].outbound_tag())
        );
        assert!(validate_xray("xray-groups-chain", &xcfg));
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

    fn tuning_settings() -> Settings {
        let mut s = Settings::default();
        s.mux.enabled = true;
        s.mux.xray_concurrency = 12;
        s.mux.xray_xudp_concurrency = 16;
        s.mux.xray_xudp_proxy_udp443 = "allow".into();
        s.mux.singbox_protocol = "yamux".into();
        s.mux.singbox_max_connections = 6;
        s.mux.singbox_padding = true;
        s.fragment.enabled = true;
        s.fragment.packets = "tlshello".into();
        s.fragment.lengths = "50-100,100-200".into();
        s.fragment.delays = "10-20,20-30".into();
        s.fragment.max_split = "5".into();
        s.fragment.final_split = true;
        s.kcp.mtu = 1400;
        s.kcp.tti = 40;
        s.kcp.uplink_capacity = 16;
        s.kcp.downlink_capacity = 128;
        s.kcp.cwnd_multiplier = 2;
        s.kcp.max_sending_window = 4_194_304;
        s.grpc.idle_timeout = 75;
        s.grpc.health_check_timeout = 25;
        s.grpc.permit_without_stream = true;
        s.grpc.initial_windows_size = 65536;
        s.happy_eyeballs.enabled = true;
        s.happy_eyeballs.try_delay_ms = 320;
        s.happy_eyeballs.prioritize_ipv6 = true;
        s.happy_eyeballs.interleave = 2;
        s.happy_eyeballs.max_concurrent_try = 6;
        s.hysteria.up_mbps = 120;
        s.hysteria.down_mbps = 80;
        s.hysteria.hop_interval_secs = 45;
        s.sniffing.enabled = true;
        s.sniffing.dest_override = vec![
            "http".into(),
            "tls".into(),
            "quic".into(),
            "fakedns".into(),
        ];
        s.sniffing.route_only = true;
        s.default_fingerprint = "firefox".into();
        s.default_user_agent = "TestUA/1.0".into();
        s.send_through = "127.0.0.10".into();
        s.bind_interface = "lo".into();
        s.cache_file_enabled = true;
        s.ipv6_enabled = true;
        s
    }

    #[test]
    fn tuning_singbox_settings_emit_and_validate() {
        let mut p = vless();
        p.id = "p-ws".into();
        p.network = "ws".into();
        p.tls = TlsMode::Tls;
        p.sni = Some("ws.example.net".into());
        p.host = Some("cdn.example.net".into());
        p.path = Some("/ws".into());

        let mut settings = tuning_settings();
        settings.send_through.clear();
        settings.bind_interface.clear();
        settings.ipv6_enabled = false;
        let cfg = build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 23808 },
            None,
            &settings,
        )
        .unwrap();
        let out = &cfg["outbounds"][0];
        assert_eq!(out["type"], "vless");
        assert_eq!(out["multiplex"]["enabled"], true);
        assert_eq!(out["multiplex"]["protocol"], "yamux");
        assert_eq!(out["multiplex"]["max_connections"], 6);
        assert_eq!(out["multiplex"]["padding"], true);
        assert_eq!(out["tls"]["fragment"], true);
        assert_eq!(out["tls"]["utls"]["fingerprint"], "firefox");
        assert_eq!(out["transport"]["headers"]["User-Agent"], "TestUA/1.0");
        assert_eq!(out["transport"]["headers"]["Host"], "cdn.example.net");
        assert_eq!(out["network_strategy"], "hybrid");
        assert_eq!(out["fallback_delay"], "320ms");
        assert!(out.get("bind_interface").is_none());
        assert_eq!(cfg["experimental"]["cache_file"]["enabled"], true);
        assert_eq!(cfg["dns"]["servers"][0]["type"], "local");
        assert_eq!(
            cfg["route"]["default_domain_resolver"]["strategy"],
            "ipv4_only"
        );
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["action"], "route-options");
        assert_eq!(rules[0]["tls_fragment"], true);
        assert_eq!(rules[1]["ip_version"], 6);
        assert_eq!(rules[1]["action"], "reject");
        assert_eq!(rules[2]["action"], "sniff");
        assert_eq!(rules[2]["sniffer"], json!(["http", "tls", "quic"]));
        assert!(validate_singbox("tuning-single", &cfg));

        // Local binding replaces happy-eyeballs network strategy (conflict in sing-box).
        settings.bind_interface = "lo".into();
        settings.send_through = "127.0.0.9".into();
        let bound = build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 23809 },
            None,
            &settings,
        )
        .unwrap();
        let bout = &bound["outbounds"][0];
        assert_eq!(bout["bind_interface"], "lo");
        assert_eq!(bout["inet4_bind_address"], "127.0.0.9");
        assert!(bout.get("network_strategy").is_none());
        assert!(validate_singbox("tuning-bound", &bound));

        // gRPC timeout reuse.
        let mut grpc = vless();
        grpc.id = "p-grpc".into();
        grpc.network = "grpc".into();
        grpc.service_name = Some("svc".into());
        grpc.tls = TlsMode::Tls;
        grpc.sni = Some("grpc.example.net".into());
        let gcfg = build_singbox_single_with_settings(
            &grpc,
            &SingleOptions { mixed_port: 23810 },
            None,
            &settings,
        )
        .unwrap();
        let tr = &gcfg["outbounds"][0]["transport"];
        assert_eq!(tr["type"], "grpc");
        assert_eq!(tr["idle_timeout"], "75s");
        assert_eq!(tr["ping_timeout"], "25s");
        assert_eq!(tr["permit_without_stream"], true);
        assert!(validate_singbox("tuning-grpc", &gcfg));

        // Hysteria2 global bandwidth defaults + hop interval.
        let mut hy = hysteria2();
        hy.id = "p-hy".into();
        hy.ports = Some("20000-30000".into());
        hy.up_mbps = None;
        hy.down_mbps = None;
        let hcfg = build_singbox_single_with_settings(
            &hy,
            &SingleOptions { mixed_port: 23811 },
            None,
            &settings,
        )
        .unwrap();
        let hout = &hcfg["outbounds"][0];
        assert_eq!(hout["up_mbps"], 120);
        assert_eq!(hout["down_mbps"], 80);
        assert_eq!(hout["hop_interval"], "45s");
        assert!(validate_singbox("tuning-hy2", &hcfg));

        // WireGuard DNS is emitted through sing-box DNS servers detoured via the endpoint.
        let mut wg = wireguard();
        wg.id = "p-wg".into();
        wg.dns = vec!["1.1.1.1".into(), "2606:4700:4700::1111".into()];
        wg.address = "wg.example.net".into();
        wg.port = 51820;
        let wcfg = build_singbox_single_with_settings(
            &wg,
            &SingleOptions { mixed_port: 23813 },
            None,
            &settings,
        )
        .unwrap();
        let wservers = wcfg["dns"]["servers"].as_array().unwrap();
        let wg1 = wservers
            .iter()
            .find(|s| s["tag"] == "wg-dns-1")
            .expect("wg dns 1");
        assert_eq!(wg1["detour"], "proxy");
        assert_eq!(wg1["server"], "1.1.1.1");
        assert!(wservers
            .iter()
            .any(|s| s["tag"] == "wg-dns-2" && s["server"] == "2606:4700:4700::1111"));
        assert_eq!(
            wcfg["route"]["default_domain_resolver"]["server"],
            "wg-dns-1"
        );
        assert_eq!(
            wcfg["route"]["default_domain_resolver"]["strategy"],
            "ipv4_only"
        );
        assert!(validate_singbox("tuning-wg-dns", &wcfg));

        // Per-profile override wins over global mux/fragment settings.
        let mut over = p.clone();
        over.transport = Some(bifrost_transport_override());
        let ocfg = build_singbox_single_with_settings(
            &over,
            &SingleOptions { mixed_port: 23812 },
            None,
            &settings,
        )
        .unwrap();
        let oout = &ocfg["outbounds"][0];
        assert_eq!(oout["multiplex"]["protocol"], "smux");
        assert_eq!(oout["multiplex"]["max_connections"], 2);
        assert_eq!(oout["tls"]["fragment"], true);
        let orules = ocfg["route"]["rules"].as_array().unwrap();
        let osniff = orules
            .iter()
            .find(|r| r["action"] == "sniff")
            .expect("sniff rule");
        assert_eq!(osniff["sniffer"], json!(["http", "tls", "quic"]));
        assert!(validate_singbox("tuning-override", &ocfg));
    }

    fn bifrost_transport_override() -> crate::model::TransportOverrides {
        let mut mux = MuxSettings::default();
        mux.enabled = true;
        mux.singbox_protocol = "smux".into();
        mux.singbox_max_connections = 2;
        let mut fragment = FragmentSettings::default();
        fragment.enabled = true;
        crate::model::TransportOverrides {
            mux: Some(mux),
            fragment: Some(fragment),
            ..Default::default()
        }
    }

    #[test]
    fn tuning_xray_settings_emit_and_validate() {
        let settings = tuning_settings();
        let mut p = reality();
        p.id = "p-xhttp".into();
        p.network = "xhttp".into();
        p.path = Some("/assignment".into());
        p.host = Some("cdn.example.net".into());
        p.mode = Some("auto".into());
        p.fingerprint = None;
        p.xhttp_extra = Some(r#"{"xPaddingBytes":"100-1000"}"#.into());
        let cfg = build_xray_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 23820 },
            None,
            &settings,
        )
        .unwrap();
        // Active outbound was wrapped for final fragment: freedom keeps tag `proxy`.
        let outs = cfg["outbounds"].as_array().unwrap();
        assert_eq!(outs.len(), 2);
        assert_eq!(outs[0]["tag"], "proxy");
        assert_eq!(outs[0]["protocol"], "freedom");
        assert_eq!(
            outs[0]["streamSettings"]["finalmask"]["tcp"][0]["type"],
            "fragment"
        );
        assert_eq!(
            outs[0]["streamSettings"]["sockopt"]["dialerProxy"],
            "fragment-proxy"
        );
        let out = &outs[1];
        assert_eq!(out["tag"], "fragment-proxy");
        assert_eq!(out["protocol"], "vless");
        assert_eq!(out["sendThrough"], "127.0.0.10");
        assert_eq!(
            out["mux"],
            json!({"enabled":true,"concurrency":12,"xudpConcurrency":16,"xudpProxyUDP443":"allow"})
        );
        let stream = &out["streamSettings"];
        assert_eq!(stream["realitySettings"]["fingerprint"], "firefox");
        let mask = &stream["finalmask"]["tcp"][0]["settings"];
        // REALITY converts tlshello to a packet range.
        assert_eq!(mask["packets"], "1-3");
        assert_eq!(mask["lengths"], json!(["50-100", "100-200"]));
        assert_eq!(mask["delays"], json!(["10-20", "20-30"]));
        assert_eq!(mask["maxSplit"], 5);
        assert_eq!(
            stream["xhttpSettings"]["extra"]["headers"]["User-Agent"],
            "TestUA/1.0"
        );
        assert_eq!(stream["sockopt"]["interface"], "lo");
        assert_eq!(stream["sockopt"]["domainStrategy"], "UseIP");
        assert_eq!(
            stream["sockopt"]["happyEyeballs"],
            json!({"tryDelayMs":320,"prioritizeIPv6":true,"interleave":2,"maxConcurrentTry":6})
        );
        let sniff = &cfg["inbounds"][0]["sniffing"];
        assert_eq!(sniff["enabled"], true);
        assert_eq!(
            sniff["destOverride"],
            json!(["http", "tls", "quic", "fakedns"])
        );
        assert_eq!(sniff["routeOnly"], true);
        assert!(validate_xray("tuning-xray-xhttp", &cfg));

        // KCP tuning + TLS fingerprint default; no final fragment wrapping.
        let mut kp = vless();
        kp.id = "p-kcp".into();
        kp.network = "kcp".into();
        kp.tls = TlsMode::Tls;
        kp.sni = Some("kcp.example.net".into());
        let mut s2 = settings.clone();
        s2.fragment.enabled = false;
        s2.fragment.final_split = false;
        let kcfg = build_xray_single_with_settings(
            &kp,
            &SingleOptions { mixed_port: 23821 },
            None,
            &s2,
        )
        .unwrap();
        let kout = &kcfg["outbounds"][0];
        assert_eq!(kout["streamSettings"]["network"], "kcp");
        assert_eq!(
            kout["streamSettings"]["kcpSettings"],
            json!({
                "mtu":1400,"tti":40,"uplinkCapacity":16,"downlinkCapacity":128,
                "cwndMultiplier":2,"maxSendingWindow":4194304
            })
        );
        assert_eq!(kout["streamSettings"]["tlsSettings"]["fingerprint"], "firefox");
        assert!(validate_xray("tuning-xray-kcp", &kcfg));

        // gRPC settings + user agent.
        let mut gp = vless();
        gp.id = "p-grpc".into();
        gp.network = "grpc".into();
        gp.service_name = Some("svc".into());
        gp.tls = TlsMode::Tls;
        gp.sni = Some("grpc.example.net".into());
        let gcfg = build_xray_single_with_settings(
            &gp,
            &SingleOptions { mixed_port: 23822 },
            None,
            &s2,
        )
        .unwrap();
        let gs = &gcfg["outbounds"][0]["streamSettings"]["grpcSettings"];
        assert_eq!(gs["idle_timeout"], 75);
        assert_eq!(gs["health_check_timeout"], 25);
        assert_eq!(gs["permit_without_stream"], true);
        assert_eq!(gs["initial_windows_size"], 65536);
        assert_eq!(gs["user_agent"], "TestUA/1.0");
        assert!(validate_xray("tuning-xray-grpc", &gcfg));

        // Local binding/happy eyeballs disabled when IPv6 is off -> UseIPv4.
        let mut s3 = s2.clone();
        s3.ipv6_enabled = false;
        let vcfg = build_xray_single_with_settings(
            &gp,
            &SingleOptions { mixed_port: 23823 },
            None,
            &s3,
        )
        .unwrap();
        let vso = &vcfg["outbounds"][0]["streamSettings"]["sockopt"];
        assert_eq!(vso["domainStrategy"], "UseIPv4");
        assert!(vso.get("happyEyeballs").is_none());
        assert!(validate_xray("tuning-xray-ipv4", &vcfg));
    }

    #[test]
    fn routing_rules_translate_to_singbox_and_validate() {
        let profiles = pool_profiles();
        let groups = vec![
            PolicyGroup::new("Group A", PolicyGroupKind::Selector, vec!["p-vmess".into()]),
        ];
        let mut settings = Settings::default();
        settings.routing.second_port = 21812;
        settings.routing.lan_port = 21813;
        settings.routing.default_outbound = "direct".into();
        settings.routing.routing_domain_strategy_singbox = "ipv6_only".into();
        settings.routing.freedom_domain_strategy_singbox = "prefer_ipv6".into();

        let mut complex = RoutingRule::new("Complex", "direct");
        complex.domain_full = vec!["full.example.org".into()];
        complex.domain_suffix = vec!["example.com".into()];
        complex.domain_keyword = vec!["ads".into()];
        complex.domain_regex = vec!["^track\\..*$".into()];
        complex.geosite = vec!["category-ads-all".into()];
        complex.ip_cidr = vec!["10.0.0.0/8".into()];
        complex.geoip = vec!["cn".into()];
        complex.ip_ext = vec!["/tmp/not-used-for-singbox.dat:cn".into()];
        complex.ports = vec!["80".into(), "1000-2000".into()];
        complex.source_ports = vec!["2000-3000".into()];
        complex.network = "tcp,udp".into();
        complex.protocol = vec!["http".into(), "tls".into()];
        complex.inbound_tags = vec!["socks".into(), "socks2".into(), "socks3".into()];
        complex.process_name = vec!["curl".into()];
        complex.source_ip = vec!["192.168.1.0/24".into()];

        let mut block = RoutingRule::new("Block trace", "block");
        block.domain_suffix = vec!["blocked.example".into()];

        let mut via_profile = RoutingRule::new("Via profile", "p-vmess");
        via_profile.domain_keyword = vec!["via-profile".into()];

        let mut via_group = RoutingRule::new("Via group", "Group A");
        via_group.inbound_tags = vec!["socks2".into()];

        let mut disabled = RoutingRule::new("Disabled rule", "direct");
        disabled.enabled = false;
        disabled.domain_suffix = vec!["ignored.example".into()];

        let mut dns_only = RoutingRule::new("DNS only", "direct");
        dns_only.rule_type = RuleType::Dns;
        dns_only.domain_suffix = vec!["dns-only.example".into()];

        settings.routing.rules = vec![
            complex,
            block,
            via_profile,
            via_group,
            disabled,
            dns_only,
        ];

        let opts = PoolOptions {
            mixed_port: 22808,
            api_port: 22809,
            active_tag: None,
            bypass_lan: true,
        };
        let cfg = build_singbox_pool_with_settings(
            &profiles,
            &groups,
            &opts,
            None,
            &settings,
        )
        .unwrap();

        let inbound_tags: Vec<&str> = cfg["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["tag"].as_str().unwrap())
            .collect();
        assert_eq!(inbound_tags, vec!["socks", "socks2", "socks3"]);
        assert_eq!(cfg["inbounds"][1]["listen_port"], 21812);
        assert_eq!(cfg["inbounds"][1]["listen"], "127.0.0.1");
        assert_eq!(cfg["inbounds"][2]["listen_port"], 21813);
        assert_eq!(cfg["inbounds"][2]["listen"], "0.0.0.0");
        assert_eq!(cfg["route"]["final"], "direct");
        assert_eq!(
            cfg["route"]["default_domain_resolver"],
            json!({"server": "local", "strategy": "ipv6_only"})
        );
        assert_eq!(cfg["dns"]["servers"][0]["tag"], "local");

        let rules = cfg["route"]["rules"].as_array().unwrap();
        let complex_rule = rules
            .iter()
            .find(|r| r.get("domain_keyword") == Some(&json!(["ads"])))
            .expect("complex rule");
        assert_eq!(complex_rule["domain"], json!(["full.example.org"]));
        assert_eq!(complex_rule["domain_suffix"], json!(["example.com"]));
        assert_eq!(complex_rule["domain_regex"], json!(["^track\\..*$"]));
        assert_eq!(
            complex_rule["rule_set"],
            json!(["geosite-category-ads-all", "geoip-cn"])
        );
        assert_eq!(complex_rule["ip_cidr"], json!(["10.0.0.0/8"]));
        assert_eq!(complex_rule["port"], json!([80]));
        assert_eq!(complex_rule["port_range"], json!(["1000:2000"]));
        assert_eq!(complex_rule["source_port_range"], json!(["2000:3000"]));
        assert_eq!(complex_rule["network"], json!(["tcp", "udp"]));
        assert_eq!(complex_rule["protocol"], json!(["http", "tls"]));
        assert_eq!(complex_rule["inbound"], json!(["socks", "socks2", "socks3"]));
        assert_eq!(complex_rule["process_name"], json!(["curl"]));
        assert_eq!(complex_rule["source_ip_cidr"], json!(["192.168.1.0/24"]));
        assert_eq!(complex_rule["outbound"], "direct");

        let block_rule = rules
            .iter()
            .find(|r| r.get("domain_suffix") == Some(&json!(["blocked.example"])))
            .expect("block rule");
        assert_eq!(block_rule["action"], "reject");
        assert!(block_rule.get("outbound").is_none());

        assert!(rules.iter().any(|r| r["outbound"] == "p-vmess"
            && r["domain_keyword"] == json!(["via-profile"])));
        assert!(rules.iter().any(|r| r["outbound"] == groups[0].outbound_tag()
            && r["inbound"] == json!(["socks2"])));
        assert!(!rules.iter().any(|r| r["domain_suffix"] == json!(["ignored.example"])));
        assert!(!rules.iter().any(|r| r["domain_suffix"] == json!(["dns-only.example"])));
        assert!(rules
            .iter()
            .any(|r| r["action"] == "resolve" && r["strategy"] == "prefer_ipv6"));
        assert!(rules.iter().any(|r| r["ip_is_private"] == true && r["outbound"] == "direct"));

        let rule_sets = cfg["route"]["rule_set"].as_array().unwrap();
        assert!(rule_sets.iter().any(|rs| rs["tag"] == "geosite-category-ads-all"
            && rs["type"] == "remote"
            && rs["format"] == "binary"
            && rs["url"]
                .as_str()
                .unwrap()
                .ends_with("/geosite-category-ads-all.srs")));
        assert!(rule_sets.iter().any(|rs| rs["tag"] == "geoip-cn"
            && rs["url"].as_str().unwrap().ends_with("/geoip-cn.srs")));
        assert!(validate_singbox("routing-pool", &cfg));

        // Single config also honours selectable final outbound (block outbound added).
        let mut single_settings = settings.clone();
        single_settings.routing.rules = vec![];
        single_settings.routing.default_outbound = "block".into();
        let single = build_singbox_single_with_settings(
            &vless(),
            &SingleOptions { mixed_port: 22820 },
            None,
            &single_settings,
        )
        .unwrap();
        assert_eq!(single["route"]["final"], "block");
        assert!(single["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["type"] == "block" && o["tag"] == "block"));
        assert!(validate_singbox("routing-single-block", &single));
    }

    #[test]
    fn routing_rules_translate_to_xray_and_validate() {
        let mut active = reality();
        active.id = "p-xr".into();
        let mut other = vless();
        other.id = "p-other".into();
        other.remarks = "Other Node".into();
        let profiles = vec![active.clone(), other];
        let groups = vec![
            PolicyGroup::new("Group A", PolicyGroupKind::Selector, vec!["p-other".into()]),
        ];
        let mut settings = Settings::default();
        settings.routing.second_port = 22832;
        settings.routing.lan_port = 22833;
        settings.routing.default_outbound = "direct".into();
        settings.routing.routing_domain_strategy_xray = "IPIfNonMatch".into();
        settings.routing.freedom_domain_strategy_xray = "UseIPv4".into();
        // Keep geo entries in a non-validated config below; Xray geo files are
        // optional local assets, so validation uses explicit CIDRs only.
        let mut complex = RoutingRule::new("Complex", "direct");
        complex.domain_full = vec!["full.example.org".into()];
        complex.domain_suffix = vec!["example.com".into()];
        complex.domain_keyword = vec!["ads".into()];
        complex.domain_regex = vec!["^track\\..*$".into()];
        complex.ip_cidr = vec!["10.0.0.0/8".into()];
        complex.ports = vec!["80".into(), "1000-2000".into()];
        complex.source_ports = vec!["2000-3000".into()];
        complex.network = "tcp,udp".into();
        complex.protocol = vec!["http".into(), "tls".into()];
        complex.inbound_tags = vec!["socks".into(), "socks2".into()];
        complex.source_ip = vec!["192.168.1.0/24".into()];

        let mut block = RoutingRule::new("Block", "block");
        block.domain_suffix = vec!["blocked.example".into()];

        let mut via_group = RoutingRule::new("Group", "Group A");
        via_group.inbound_tags = vec!["socks3".into()];

        let mut via_profile = RoutingRule::new("Other", "Other Node");
        via_profile.domain_keyword = vec!["other".into()];

        let mut disabled = RoutingRule::new("Disabled", "direct");
        disabled.enabled = false;
        disabled.domain_suffix = vec!["disabled.example".into()];

        let mut dns_only = RoutingRule::new("DNS", "direct");
        dns_only.rule_type = RuleType::Dns;
        dns_only.domain_suffix = vec!["dns.example".into()];

        settings.routing.rules = vec![
            complex,
            block,
            via_group,
            via_profile,
            disabled,
            dns_only,
        ];

        let cfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &groups,
            &SingleOptions { mixed_port: 22830 },
            None,
            &settings,
        )
        .unwrap();

        let inbounds = cfg["inbounds"].as_array().unwrap();
        assert_eq!(inbounds.len(), 3);
        assert_eq!(inbounds[0]["tag"], "socks");
        assert_eq!(inbounds[1]["tag"], "socks2");
        assert_eq!(inbounds[1]["port"], 22832);
        assert_eq!(inbounds[2]["tag"], "socks3");
        assert_eq!(inbounds[2]["port"], 22833);
        assert_eq!(inbounds[2]["listen"], "0.0.0.0");

        let outs = cfg["outbounds"].as_array().unwrap();
        let direct = outs.iter().find(|o| o["tag"] == "direct").expect("direct outbound");
        assert_eq!(direct["protocol"], "freedom");
        assert_eq!(direct["settings"]["domainStrategy"], "UseIPv4");
        assert!(outs.iter().any(|o| o["tag"] == "block" && o["protocol"] == "blackhole"));

        let routing = &cfg["routing"];
        assert_eq!(routing["domainStrategy"], "IPIfNonMatch");
        let rules = routing["rules"].as_array().unwrap();
        let complex_rule = rules
            .iter()
            .find(|r| r.get("domain") == Some(&json!([
                "full:full.example.org",
                "domain:example.com",
                "keyword:ads",
                "regexp:^track\\..*$"
            ])))
            .expect("complex xray rule");
        assert_eq!(complex_rule["ip"], json!(["10.0.0.0/8"]));
        assert_eq!(complex_rule["port"], "80,1000-2000");
        assert_eq!(complex_rule["sourcePort"], "2000-3000");
        assert_eq!(complex_rule["network"], "tcp,udp");
        assert_eq!(complex_rule["protocol"], json!(["http", "tls"]));
        assert_eq!(complex_rule["inboundTag"], json!(["socks", "socks2"]));
        assert_eq!(complex_rule["source"], json!(["192.168.1.0/24"]));
        assert_eq!(complex_rule["outboundTag"], "direct");

        let block_rule = rules
            .iter()
            .find(|r| r.get("domain") == Some(&json!(["domain:blocked.example"])))
            .expect("block rule");
        assert_eq!(block_rule["outboundTag"], "block");

        assert!(rules.iter().any(|r| r["balancerTag"] == groups[0].outbound_tag()
            && r["inboundTag"] == json!(["socks3"])));
        assert!(rules.iter().any(|r| r["outboundTag"] == "p-other"
            && r["domain"] == json!(["keyword:other"])));
        assert!(!rules.iter().any(|r| r["domain"] == json!(["domain:disabled.example"])));
        assert!(!rules.iter().any(|r| r["domain"] == json!(["domain:dns.example"])));
        // Bypass LAN rule is emitted when custom routing is active.
        assert!(rules.iter().any(|r| r["outboundTag"] == "direct"
            && r["ip"].as_array().is_some_and(|a| a.iter().any(|v| v == "192.168.0.0/16"))));
        // Catch-all final outbound rule is last.
        let last = rules.last().unwrap();
        assert_eq!(last["outboundTag"], "direct");
        assert_eq!(last["inboundTag"], json!(["socks", "socks2", "socks3"]));
        assert!(validate_xray("routing-xray", &cfg));

        // Geosite / geoip / ext / process translation is visible in JSON even
        // though local geo files are required to run the check.
        let mut geo = RoutingRule::new("Geo", "direct");
        geo.geosite = vec!["cn".into()];
        geo.geoip = vec!["cn".into()];
        geo.ip_ext = vec!["/tmp/geo.dat:custom".into()];
        geo.process_name = vec!["curl".into()];
        settings.routing.rules = vec![geo];
        settings.routing.default_outbound = "proxy".into();
        let geo_cfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 22831 },
            None,
            &settings,
        )
        .unwrap();
        let geo_rule = &geo_cfg["routing"]["rules"][0];
        assert_eq!(geo_rule["domain"], json!(["geosite:cn"]));
        assert_eq!(geo_rule["ip"], json!(["geoip:cn", "ext:/tmp/geo.dat:custom"]));
        assert!(geo_rule.get("processName").is_none());

        // Policy group and final-outbound behavior without custom rules keeps
        // legacy shape (no extra direct outbound unless needed).
        let plain = build_xray_config_with_settings(
            &active,
            &profiles,
            &groups,
            &SingleOptions { mixed_port: 22834 },
            None,
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(
            plain["routing"]["rules"][0]["balancerTag"],
            json!(groups[0].outbound_tag())
        );
        assert_eq!(plain["routing"]["rules"].as_array().unwrap().len(), 1);
        assert!(validate_xray("routing-xray-plain", &plain));
    }

    #[test]
    fn routing_custom_files_and_rule_set_paths() {
        let dir = std::env::temp_dir().join(format!(
            "bifrost-routing-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source_rs = dir.join("custom.json");
        std::fs::write(
            &source_rs,
            r#"{"version":1,"rules":[{"domain_suffix":["custom.example"]}]}"#,
        )
        .unwrap();
        let xray_rules = dir.join("xray-rules.json");
        std::fs::write(
            &xray_rules,
            r#"[{"type":"field","domain":["domain:file.example"],"outboundTag":"direct"}]"#,
        )
        .unwrap();

        let mut p = vless();
        p.id = "p-sb".into();
        let mut settings = Settings::default();
        settings.routing.custom_ruleset_path_singbox = source_rs.to_string_lossy().to_string();
        let mut rule = RoutingRule::new("Custom rule set", "direct");
        rule.geosite = vec!["custom:custom-custom".into()];
        settings.routing.rules = vec![rule];
        let sbox = build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 22840 },
            None,
            &settings,
        )
        .unwrap();
        let sets = sbox["route"]["rule_set"].as_array().unwrap();
        assert!(sets.iter().any(|rs| rs["type"] == "local"
            && rs["tag"] == "custom-custom"
            && rs["format"] == "source"
            && rs["path"] == source_rs.to_string_lossy().as_ref()));
        assert!(sbox["route"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["rule_set"] == json!(["custom-custom"]) && r["outbound"] == "direct"));
        assert!(validate_singbox("routing-custom-srs", &sbox));

        let mut xp = reality();
        xp.id = "p-xrfile".into();
        let mut xsettings = Settings::default();
        xsettings.routing.custom_ruleset_path_xray = xray_rules.to_string_lossy().to_string();
        xsettings.routing.default_outbound = "direct".into();
        let xcfg = build_xray_config_with_settings(
            &xp,
            &[xp.clone()],
            &[],
            &SingleOptions { mixed_port: 22841 },
            None,
            &xsettings,
        )
        .unwrap();
        let rules = xcfg["routing"]["rules"].as_array().unwrap();
        assert!(rules.iter().any(|r| r["domain"] == json!(["domain:file.example"])
            && r["outboundTag"] == "direct"));
        assert!(validate_xray("routing-custom-xray-file", &xcfg));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dns_singbox_basic_rules_and_fakeip_emit_and_validate() {
        let mut p = vless();
        p.id = "p-dns".into();
        let mut settings = Settings::default();
        settings.dns.enabled = true;
        settings.dns.add_common_hosts = true;
        settings.dns.hosts = "resolver.example 1.1.1.1\ncdn.example 203.0.113.5 203.0.113.6".into();
        settings.dns.direct_dns = "223.5.5.5, https://dns.alidns.com/dns-query".into();
        settings.dns.remote_dns = "https://1.1.1.1/dns-query, 8.8.8.8:53".into();
        settings.dns.bootstrap_dns = "8.8.8.8".into();
        settings.dns.direct_expected_ips = "geoip:cn, 192.168.0.0/16".into();
        settings.dns.fakeip_enabled = true;
        settings.dns.fakeip_global = true;
        settings.dns.fakeip_ipv6_enabled = true;
        settings.dns.fakeip_filter = "time.example, local".into();
        settings.dns.block_binding_query = true;
        settings.dns.block_svcb_https = true;
        settings.dns.serve_stale = true;
        settings.dns.parallel_query = true;
        settings.dns.strategy_freedom = "UseIPv4".into();
        settings.dns.strategy_proxy = "UseIP".into();
        settings.dns.strategy_proxy_dial = "UseIPv4".into();

        let mut direct = RoutingRule::new("Direct China", "direct");
        direct.rule_type = RuleType::Dns;
        direct.domain_suffix = vec!["example.cn".into()];
        direct.geosite = vec!["cn".into()];

        let mut remote_all = RoutingRule::new("Remote all", "proxy");
        remote_all.rule_type = RuleType::All;
        remote_all.domain_suffix = vec!["example.com".into()];

        let mut blocked = RoutingRule::new("Block ads", "block");
        blocked.rule_type = RuleType::Dns;
        blocked.domain_full = vec!["ads.example".into()];

        settings.routing.rules = vec![direct, remote_all, blocked];

        let cfg = build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 24808 },
            None,
            &settings,
        )
        .unwrap();
        let servers = cfg["dns"]["servers"].as_array().unwrap();
        let local = servers
            .iter()
            .find(|s| s["tag"] == "local")
            .expect("local server");
        assert_eq!(local["type"], "udp");
        assert_eq!(local["server"], "8.8.8.8");
        let remote = servers
            .iter()
            .find(|s| s["tag"] == "remote-dns")
            .expect("remote dns");
        assert_eq!(remote["type"], "https");
        assert_eq!(remote["server"], "1.1.1.1");
        assert_eq!(remote["path"], "/dns-query");
        assert_eq!(remote["detour"], "proxy");
        let direct_srv = servers
            .iter()
            .find(|s| s["tag"] == "direct-dns")
            .expect("direct dns");
        assert_eq!(direct_srv["type"], "udp");
        assert_eq!(direct_srv["server"], "223.5.5.5");
        let direct2 = servers
            .iter()
            .find(|s| s["tag"] == "direct-dns-2")
            .expect("direct dns 2");
        assert_eq!(direct2["type"], "https");
        assert_eq!(direct2["domain_resolver"], "hosts");
        let hosts_srv = servers
            .iter()
            .find(|s| s["type"] == "hosts")
            .expect("hosts server");
        assert_eq!(hosts_srv["predefined"]["resolver.example"], json!(["1.1.1.1"]));
        assert_eq!(
            hosts_srv["predefined"]["cdn.example"],
            json!(["203.0.113.5", "203.0.113.6"])
        );
        assert!(hosts_srv["predefined"].get("dns.google").is_some());
        let fake = servers
            .iter()
            .find(|s| s["type"] == "fakeip")
            .expect("fakeip server");
        assert_eq!(fake["inet4_range"], "198.18.0.0/15");
        assert_eq!(fake["inet6_range"], "fc00::/18");

        let drules = cfg["dns"]["rules"].as_array().unwrap();
        assert!(drules.iter().any(|r| r["query_type"] == json!([64, 65])
            && r["action"] == "predefined"
            && r["rcode"] == "NOERROR"));
        assert!(drules.iter().any(|r| r["type"] == "logical"
            && r["server"] == "fakeip"
            && r["rules"][0]["query_type"] == json!([1, 28])));
        assert!(drules.iter().any(|r| r["domain"] == json!(["resolver.example", "cdn.example", "localhost", "dns.google", "dns.alidns.com", "dns.pub", "doh.pub", "one.one.one.one", "cloudflare-dns.com", "dns.quad9.net"])
            || r["server"] == "hosts"));
        assert!(drules.iter().any(|r| r["domain_suffix"] == json!(["example.cn"])
            && r["ip_cidr"] == json!(["192.168.0.0/16"])
            && r["server"] == "direct-dns"));
        assert!(drules.iter().any(|r| r["domain_suffix"] == json!(["example.cn"])
            && r["server"] == "remote-dns"));
        assert!(drules.iter().any(|r| r["domain_suffix"] == json!(["example.com"])
            && r["server"] == "remote-dns"));
        assert!(drules.iter().any(|r| r["domain"] == json!(["ads.example"])
            && r["action"] == "predefined"
            && r["rcode"] == "NXDOMAIN"));
        assert_eq!(cfg["dns"]["final"], "remote-dns");
        assert_eq!(cfg["dns"]["strategy"], "ipv4_only");
        assert_eq!(
            cfg["route"]["default_domain_resolver"],
            json!({"server": "local", "strategy": "prefer_ipv4"})
        );
        let out = &cfg["outbounds"][0];
        assert_eq!(
            out["domain_resolver"],
            json!({"server": "local", "strategy": "ipv4_only"})
        );
        // `all` rules emit into both route and DNS; DNS-only rules stay out of route.
        let rr = cfg["route"]["rules"].as_array().unwrap();
        assert!(rr.iter().any(|r| r["domain_suffix"] == json!(["example.com"])
            && r["outbound"] == "proxy"));
        assert!(!rr.iter().any(|r| r["domain_suffix"] == json!(["example.cn"])));
        assert!(validate_singbox("dns-singbox-basic", &cfg));

        // Pool path emits the same DNS section.
        let mut s2 = settings.clone();
        s2.dns.direct_expected_ips.clear();
        s2.dns.fakeip_global = false;
        s2.routing.default_outbound = "direct".into();
        let opts = PoolOptions {
            mixed_port: 24809,
            api_port: 24810,
            active_tag: None,
            bypass_lan: true,
        };
        let pool = build_singbox_pool_with_settings(&[p.clone()], &[], &opts, None, &s2).unwrap();
        assert_eq!(pool["dns"]["final"], "direct-dns");
        let prules = pool["dns"]["rules"].as_array().unwrap();
        assert!(prules.iter().any(|r| r["domain_suffix"] == json!(["example.com"])
            && r["server"] == "fakeip"
            && r["query_type"] == json!([1, 28])));
        assert!(prules.iter().any(|r| r["server"] == "fakeip"
            && r["query_type"] == json!([1, 28])));
        assert!(validate_singbox("dns-singbox-pool", &pool));

        // Blocking AAAA drops the IPv6 FakeIP range and forces ipv4_only.
        let mut s3 = settings.clone();
        s3.dns.block_aaaa = true;
        let cfg3 = build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 24811 },
            None,
            &s3,
        )
        .unwrap();
        let fake3 = cfg3["dns"]["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["type"] == "fakeip")
            .unwrap();
        assert!(fake3.get("inet6_range").is_none());
        assert!(cfg3["dns"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["query_type"] == json!([28])));
        assert_eq!(cfg3["dns"]["strategy"], "ipv4_only");
        assert!(validate_singbox("dns-singbox-block-aaaa", &cfg3));
    }

    #[test]
    fn dns_singbox_raw_override_and_default_render() {
        let p = vless();
        let mut settings = Settings::default();
        settings.dns.enabled = true;
        settings.dns.singbox_dns_json =
            r#"{"servers":[{"type":"udp","tag":"my-dns","server":"9.9.9.9"}],"final":"my-dns"}"#
                .into();
        let cfg = build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 24820 },
            None,
            &settings,
        )
        .unwrap();
        assert!(cfg["dns"]["servers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["tag"] == "my-dns" && s["server"] == "9.9.9.9"));
        assert!(cfg["dns"]["servers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["tag"] == "local"));
        assert!(validate_singbox("dns-singbox-raw", &cfg));

        let mut bad = settings.clone();
        bad.dns.singbox_dns_json = "{not json".into();
        assert!(build_singbox_single_with_settings(
            &p,
            &SingleOptions { mixed_port: 24821 },
            None,
            &bad,
        )
        .is_err());

        let mut defaults = Settings::default();
        defaults.dns.enabled = true;
        let rendered = default_singbox_dns_json(&defaults);
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        assert!(parsed["servers"].as_array().is_some_and(|s| !s.is_empty()));
        let rendered_x = default_xray_dns_json(&defaults);
        let parsed_x: Value = serde_json::from_str(&rendered_x).unwrap();
        assert_eq!(parsed_x["tag"], "dns-module");
    }

    #[test]
    fn dns_xray_basic_rules_fakeip_and_strategies_validate() {
        let mut active = reality();
        active.id = "p-xr-dns".into();
        let profiles = vec![active.clone()];
        let mut settings = Settings::default();
        settings.dns.enabled = true;
        settings.dns.add_common_hosts = true;
        settings.dns.hosts = "resolver.example 1.1.1.1\ncdn.example 203.0.113.5".into();
        settings.dns.direct_dns = "223.5.5.5".into();
        settings.dns.remote_dns = "https://dns.google/dns-query".into();
        settings.dns.bootstrap_dns = "8.8.8.8".into();
        settings.dns.direct_expected_ips = "192.168.0.0/16".into();
        settings.dns.fakeip_enabled = true;
        settings.dns.fakeip_global = true;
        settings.dns.fakeip_ipv6_enabled = true;
        settings.dns.serve_stale = true;
        settings.dns.parallel_query = true;
        settings.dns.strategy_freedom = "UseIPv4".into();
        settings.dns.strategy_proxy = "UseIP".into();
        settings.dns.strategy_proxy_dial = "UseIPv4".into();

        let mut direct = RoutingRule::new("Direct China", "direct");
        direct.rule_type = RuleType::Dns;
        direct.domain_suffix = vec!["example.cn".into()];

        let mut remote_all = RoutingRule::new("Remote all", "proxy");
        remote_all.rule_type = RuleType::All;
        remote_all.domain_suffix = vec!["example.com".into()];

        let mut blocked = RoutingRule::new("Block ads", "block");
        blocked.rule_type = RuleType::Dns;
        blocked.domain_full = vec!["ads.example".into()];

        settings.routing.rules = vec![direct, remote_all, blocked];

        let cfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 24830 },
            None,
            &settings,
        )
        .unwrap();
        let dns = &cfg["dns"];
        assert_eq!(dns["tag"], "dns-module");
        assert_eq!(dns["disableFallbackIfMatch"], true);
        assert_eq!(dns["serveStale"], true);
        assert_eq!(dns["enableParallelQuery"], true);
        assert_eq!(dns["hosts"]["resolver.example"], json!(["1.1.1.1"]));
        assert!(dns["hosts"].get("dns.google").is_some());
        let servers = dns["servers"].as_array().unwrap();
        assert!(servers.iter().any(|s| s["address"] == "8.8.8.8"
            && s["domains"]
                .as_array()
                .is_some_and(|d| d.iter().any(|v| v == "full:dns.google"))));
        assert!(servers.iter().any(|s| s["address"] == "fakedns"
            && s.get("domains").is_some()));
        let direct_srv = servers
            .iter()
            .find(|s| s["tag"] == "direct-dns"
                && s["domains"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|v| v == "domain:example.cn")))
            .expect("xray direct dns server");
        assert_eq!(direct_srv["expectedIPs"], json!(["192.168.0.0/16"]));
        assert!(servers.iter().any(|s| s["address"] == "https://dns.google/dns-query"
            && s["domains"]
                .as_array()
                .is_some_and(|d| d.iter().any(|v| v == "domain:example.com"))));
        assert!(!servers.iter().any(|s| s["domains"]
            .as_array()
            .is_some_and(|d| d.iter().any(|v| v == "full:ads.example"))));

        let fakedns = cfg["fakedns"].as_array().unwrap();
        assert_eq!(fakedns.len(), 2);
        assert_eq!(fakedns[0]["ipPool"], "198.18.0.0/15");
        assert_eq!(fakedns[0]["poolSize"], 131_071);
        assert_eq!(fakedns[1]["ipPool"], "fc00::/18");

        let sniff = &cfg["inbounds"][0]["sniffing"];
        assert_eq!(sniff["enabled"], true);
        assert!(sniff["destOverride"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "fakedns"));

        let outs = cfg["outbounds"].as_array().unwrap();
        let proxy = outs.iter().find(|o| o["tag"] == "proxy").unwrap();
        assert_eq!(proxy["targetStrategy"], "UseIP");
        assert_eq!(
            proxy["streamSettings"]["sockopt"]["domainStrategy"],
            "UseIPv4"
        );
        let direct_out = outs.iter().find(|o| o["tag"] == "direct").unwrap();
        assert_eq!(direct_out["settings"]["domainStrategy"], "UseIPv4");

        let rules = cfg["routing"]["rules"].as_array().unwrap();
        assert!(rules.iter().any(|r| r["inboundTag"] == json!(["direct-dns"])
            && r["outboundTag"] == "direct"));
        assert!(rules.iter().any(|r| r["inboundTag"] == json!(["dns-module"])
            && r["outboundTag"] == "proxy"));
        assert!(rules.iter().any(|r| r["domain"] == json!(["domain:example.com"])
            && r["outboundTag"] == "proxy"));
        assert!(!rules.iter().any(|r| r["domain"] == json!(["domain:example.cn"])));
        assert!(validate_xray("dns-xray-basic", &cfg));

        // Regional geosite + geoip expected IPs are translated too (not validatable
        // without local geo assets, so check the JSON only).
        let mut geo = settings.clone();
        geo.dns.direct_expected_ips = "192.168.1.0/24, geoip:cn".into();
        let mut geo_direct = RoutingRule::new("Direct geo", "direct");
        geo_direct.rule_type = RuleType::Dns;
        geo_direct.geosite = vec!["cn".into()];
        geo.routing.rules = vec![geo_direct];
        let geo_cfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 24831 },
            None,
            &geo,
        )
        .unwrap();
        assert!(geo_cfg["dns"]["servers"].as_array().unwrap().iter().any(|s| {
            s["domains"].as_array().is_some_and(|d| {
                d.iter().any(|v| v == "geosite:cn")
            }) && s["expectedIPs"].as_array().is_some_and(|a| {
                a.iter().any(|v| v == "geoip:cn")
                    && a.iter().any(|v| v == "192.168.1.0/24")
            })
        }));

        // Blocking AAAA forces UseIPv4 and keeps FakeDNS IPv4-only.
        let mut block = settings.clone();
        block.dns.block_aaaa = true;
        block.dns.direct_expected_ips.clear();
        let bcfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 24832 },
            None,
            &block,
        )
        .unwrap();
        assert_eq!(bcfg["dns"]["queryStrategy"], "UseIPv4");
        assert!(bcfg["fakedns"].is_object());
        assert_eq!(bcfg["fakedns"]["ipPool"], "198.18.0.0/15");
        assert!(validate_xray("dns-xray-block-aaaa", &bcfg));
    }

    #[test]
    fn dns_xray_raw_override_validates() {
        let active = reality();
        let profiles = vec![active.clone()];
        let mut settings = Settings::default();
        settings.dns.enabled = true;
        settings.dns.xray_dns_json =
            r#"{"servers":["9.9.9.9"],"queryStrategy":"UseIPv4","tag":"custom-dns"}"#.into();
        let cfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 24840 },
            None,
            &settings,
        )
        .unwrap();
        assert_eq!(cfg["dns"]["tag"], "custom-dns");
        assert_eq!(cfg["dns"]["servers"], json!(["9.9.9.9"]));
        assert!(cfg["routing"]["rules"].as_array().unwrap().iter().any(|r| {
            r["inboundTag"] == json!(["custom-dns"]) && r["outboundTag"] == "proxy"
        }));
        assert!(validate_xray("dns-xray-raw", &cfg));
    }

    #[test]
    fn pre_resolve_server_domain_keeps_sni_and_host() {
        let mut p = crate::link::parse_link(
            "vless://11111111-2222-3333-4444-555555555555@localhost:443?encryption=none&security=tls&type=ws&path=%2Fws#Local",
        )
        .unwrap();
        assert!(pre_resolve_server_domain(&mut p));
        assert!(p.address.parse::<std::net::IpAddr>().is_ok());
        assert_eq!(p.sni.as_deref(), Some("localhost"));
        assert_eq!(p.host.as_deref(), Some("localhost"));
        // Already an IP: no-op on a second pass.
        assert!(!pre_resolve_server_domain(&mut p));

        let mut plain = crate::link::parse_link(
            "vless://11111111-2222-3333-4444-555555555555@localhost:80?encryption=none&type=ws&path=%2Fws#Plain",
        )
        .unwrap();
        assert!(pre_resolve_server_domain(&mut plain));
        assert_eq!(plain.sni, None);
        assert_eq!(plain.host.as_deref(), Some("localhost"));
    }


    #[test]
    fn tun_singbox_native_config_and_routing_validate() {
        let active = reality();
        let profiles = pool_profiles();
        let mut settings = Settings::default();
        settings.tun = crate::model::TunSettings {
            enabled: true,
            integration: "singbox".into(),
            stack: "mixed".into(),
            mtu: 9000,
            auto_route: true,
            strict_route: true,
            auto_redirect: true,
            icmp_policy: "direct".into(),
            dns_mode: "hijack".into(),
            route_exclude_addresses: "192.168.0.0/16, 2001:db8::/32".into(),
            route_addresses: "0.0.0.0/0, ::/0".into(),
            ..crate::model::TunSettings::default()
        };
        // A routing rule targeting the TUN inbound tag still works.
        let mut rule = crate::model::RoutingRule::new("TUN direct", "direct");
        rule.inbound_tags = vec!["tun".into()];
        rule.domain_suffix = vec!["tun.example".into()];
        settings.routing.rules.push(rule);

        let cfg = build_singbox_pool_with_settings(
            &profiles,
            &[],
            &PoolOptions {
                mixed_port: 24850,
                api_port: 24851,
                active_tag: Some(&active.id),
                bypass_lan: true,
            },
            None,
            &settings,
        )
        .unwrap();
        let inbounds = cfg["inbounds"].as_array().unwrap();
        let tun = inbounds
            .iter()
            .find(|i| i["type"] == "tun" && i["tag"] == "tun")
            .expect("tun inbound emitted");
        assert_eq!(tun["interface_name"], "bifrost0");
        assert_eq!(
            tun["address"],
            json!(["172.19.0.1/30", "fdfe:dcba:9876::1/126"])
        );
        assert!(tun.get("inet4_address").is_none());
        assert!(tun.get("inet6_address").is_none());
        assert_eq!(tun["mtu"], 9000);
        assert_eq!(tun["stack"], "mixed");
        assert_eq!(tun["auto_route"], true);
        assert_eq!(tun["strict_route"], true);
        assert_eq!(tun["auto_redirect"], true);
        assert_eq!(
            tun["route_exclude_address"],
            json!(["192.168.0.0/16", "2001:db8::/32"])
        );
        assert_eq!(tun["route_address"], json!(["0.0.0.0/0", "::/0"]));
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules
            .iter()
            .any(|r| r["protocol"] == json!(["dns"]) && r["action"] == "hijack-dns"));
        assert!(rules
            .iter()
            .any(|r| r["protocol"] == json!(["icmp"]) && r["outbound"] == "direct"));
        assert!(rules
            .iter()
            .any(|r| r["inbound"] == json!(["tun"]) && r["outbound"] == "direct"));
        assert_eq!(cfg["dns"]["servers"][0]["tag"], "local");
        assert!(validate_singbox("tun-pool", &cfg));

        let single = build_singbox_single_with_settings(
            &active,
            &SingleOptions { mixed_port: 24852 },
            None,
            &settings,
        )
        .unwrap();
        assert!(single["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "tun" && i["tag"] == "tun"));
        let srules = single["route"]["rules"].as_array().unwrap();
        assert!(srules.iter().any(|r| r["action"] == "hijack-dns"));
        assert!(srules
            .iter()
            .any(|r| r["protocol"] == json!(["icmp"]) && r["outbound"] == "direct"));
        assert!(validate_singbox("tun-single", &single));

        // ICMP block uses action reject without needing a block outbound.
        settings.tun.icmp_policy = "block".into();
        let blocked = build_singbox_single_with_settings(
            &active,
            &SingleOptions { mixed_port: 24853 },
            None,
            &settings,
        )
        .unwrap();
        assert!(blocked["route"]["rules"].as_array().unwrap().iter().any(
            |r| r["protocol"] == json!(["icmp"]) && r["action"] == "reject"
        ));
        assert!(validate_singbox("tun-icmp-block", &blocked));

        // Disabling TUN leaves generated configs unchanged.
        settings.tun.enabled = false;
        let plain = build_singbox_single_with_settings(
            &active,
            &SingleOptions { mixed_port: 24854 },
            None,
            &settings,
        )
        .unwrap();
        assert!(!plain["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "tun"));
        assert!(!plain["route"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["protocol"] == json!(["dns"])));
    }

    #[test]
    fn tun_xray_route_only_frontend_and_xray_rules_validate() {
        let active = reality();
        let profiles = vec![active.clone()];
        let mut settings = Settings::default();
        settings.tun = crate::model::TunSettings {
            enabled: true,
            integration: "xray_route_only".into(),
            stack: "system".into(),
            mtu: 1500,
            auto_route: true,
            strict_route: false,
            route_exclude_addresses: "10.0.0.0/8".into(),
            icmp_policy: "block".into(),
            ..crate::model::TunSettings::default()
        };
        // Native sing-box config skips the tun inbound in front-end mode.
        let single = build_singbox_single_with_settings(
            &reality(),
            &SingleOptions { mixed_port: 24860 },
            None,
            &settings,
        )
        .unwrap();
        assert!(!single["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "tun"));

        let frontend = build_singbox_tun_frontend_config(&settings, 24860).unwrap();
        let tun = &frontend["inbounds"][0];
        assert_eq!(tun["type"], "tun");
        assert_eq!(tun["tag"], "tun");
        assert_eq!(tun["stack"], "system");
        assert_eq!(tun["mtu"], 1500);
        assert_eq!(tun["strict_route"], false);
        assert_eq!(tun["route_exclude_address"], json!(["10.0.0.0/8"]));
        assert_eq!(frontend["outbounds"][0]["type"], "socks");
        assert_eq!(frontend["outbounds"][0]["server"], "127.0.0.1");
        assert_eq!(frontend["outbounds"][0]["server_port"], 24860);
        assert_eq!(frontend["route"]["final"], "proxy");
        assert!(validate_singbox("tun-frontend", &frontend));

        let xcfg = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 24861 },
            None,
            &settings,
        )
        .unwrap();
        assert!(!xcfg["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["protocol"] == "tun"));
        let rules = xcfg["routing"]["rules"].as_array().unwrap();
        assert!(rules
            .iter()
            .any(|r| r["protocol"] == json!(["icmp"]) && r["outboundTag"] == "block"));
        assert!(xcfg["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["tag"] == "block"));
        assert!(validate_xray("tun-xray-route-only", &xcfg));

        // Native sing-box mode on an Xray profile does not invent a TUN inbound.
        settings.tun.integration = "singbox".into();
        let xcfg2 = build_xray_config_with_settings(
            &active,
            &profiles,
            &[],
            &SingleOptions { mixed_port: 24862 },
            None,
            &settings,
        )
        .unwrap();
        assert!(xcfg2.get("inbounds").is_some());
        assert!(!xcfg2["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["protocol"] == "tun"));
        assert!(validate_xray("tun-xray-native-skip", &xcfg2));
    }


    #[test]
    fn log_levels_and_singbox_mixin_apply_to_generated_configs() {
        use crate::model::{ClashSettings, LogSettings};
        assert_eq!(canonical_log_level("WARNING"), "warn");
        assert_eq!(canonical_log_level("none"), "none");
        assert_eq!(singbox_log_level("warn"), "warn");
        assert_eq!(singbox_log_level("none"), "panic");
        assert_eq!(xray_log_level("warn"), "warning");
        assert_eq!(xray_log_level("none"), "none");
        assert_eq!(xray_log_level("debug"), "debug");

        let profile = Profile {
            remarks: "N".into(),
            protocol: Protocol::Vless,
            address: "203.0.113.1".into(),
            port: 443,
            uuid: Some("00000000-0000-4000-8000-000000000001".into()),
            network: "tcp".into(),
            tls: TlsMode::Tls,
            sni: Some("example.net".into()),
            ..Profile::default()
        };
        let mut settings = Settings::default();
        settings.log = LogSettings { level: "debug".into(), to_file: false };
        settings.clash = ClashSettings {
            mixin_json: Some(r#"{"log":{"timestamp":true},"inbounds":[]}"#.into()),
            ..ClashSettings::default()
        };
        let opts = PoolOptions { mixed_port: 21081, api_port: 21082, active_tag: None, bypass_lan: true };
        let cfg = build_singbox_pool_with_settings(&[profile.clone()], &[], &opts, None, &settings).unwrap();
        assert_eq!(cfg["log"]["level"], "debug");
        assert_eq!(cfg["log"]["timestamp"], true);
        // Mixin array overrides generated inbounds (deep merge replaces arrays).
        assert_eq!(cfg["inbounds"], serde_json::json!([]));

        let single = build_singbox_single_with_settings(
            &profile,
            &SingleOptions { mixed_port: 21083 },
            None,
            &settings,
        )
        .unwrap();
        assert_eq!(single["log"]["level"], "debug");
        assert_eq!(single["log"]["timestamp"], true);

        settings.log.level = "none".into();
        settings.clash.mixin_json = None;
        let xcfg = build_xray_config_with_settings(
            &profile,
            std::slice::from_ref(&profile),
            &[],
            &SingleOptions { mixed_port: 21084 },
            None,
            &settings,
        )
        .unwrap();
        assert_eq!(xcfg["log"]["loglevel"], "none");
        settings.log.level = "info".into();
        let xcfg2 = build_xray_config_with_settings(
            &profile,
            std::slice::from_ref(&profile),
            &[],
            &SingleOptions { mixed_port: 21085 },
            None,
            &settings,
        )
        .unwrap();
        assert_eq!(xcfg2["log"]["loglevel"], "info");
    }

}
