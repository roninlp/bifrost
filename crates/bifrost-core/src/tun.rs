//! TUN mode settings validation, sanitization and sing-box `tun` inbound translation.
//!
//! sing-box 1.13 removed the legacy `inet4_address`/`inet6_address` fields; the
//! current schema uses `address` as a list of CIDRs. Xray has no native TUN
//! inbound, so the `xray_route_only` integration runs a companion sing-box TUN
//! front-end forwarding into the local mixed (SOCKS5/HTTP) inbound.

use crate::dns::{normalize_cidr, parse_cidr};
use crate::model::TunSettings;
use serde_json::{Map, Value, json};

pub const DEFAULT_TUN_INTERFACE: &str = "bifrost0";

/// Split a comma/semicolon/whitespace/newline separated CIDR list and return
/// normalized `ip/prefix` entries. Invalid tokens are dropped.
pub fn parse_cidr_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in text.split(|c: char| {
        c == ',' || c == ';' || c == '\n' || c == '\r' || c == '\t' || c == ' '
    }) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(norm) = normalize_cidr(token)
            && !out.contains(&norm)
        {
            out.push(norm);
        }
    }
    out
}

/// Validate a CIDR list strictly: returns an error for the first invalid entry.
pub fn validate_cidr_list(text: &str, label: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for token in text.split(|c: char| {
        c == ',' || c == ';' || c == '\n' || c == '\r' || c == '\t' || c == ' '
    }) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if parse_cidr(token).is_none() {
            return Err(format!("{label}: invalid CIDR “{token}”"));
        }
        if let Some(norm) = normalize_cidr(token)
            && !out.contains(&norm)
        {
            out.push(norm);
        }
    }
    Ok(out)
}

/// TUN address entries from the configured IPv4/IPv6 CIDRs.
pub fn addresses(t: &TunSettings) -> Vec<String> {
    let mut out = Vec::new();
    for raw in [&t.ipv4_address, &t.ipv6_address] {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        if let Some(norm) = normalize_cidr(raw)
            && !out.contains(&norm)
        {
            out.push(norm);
        }
    }
    out
}

/// The TUN gateway address (first configured IPv4, else IPv6) without prefix.
pub fn gateway_address(t: &TunSettings) -> Option<String> {
    for raw in [&t.ipv4_address, &t.ipv6_address] {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        if let Some((ip, _)) = parse_cidr(raw) {
            return Some(ip.to_string());
        }
    }
    None
}

/// Normalize the `stack` value; unknown values fall back to `mixed`.
pub fn canonical_stack(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "gvisor" => "gvisor".to_string(),
        "system" => "system".to_string(),
        _ => "mixed".to_string(),
    }
}

pub fn canonical_integration(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "linux_helper" if cfg!(target_os="linux") => "linux_helper".into(),
        "xray_route_only" | "xray" | "route_only" | "legacy" => "xray_route_only".to_string(),
        _ => "singbox".to_string(),
    }
}

pub fn canonical_icmp_policy(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "direct" => "direct".to_string(),
        "proxy" => "proxy".to_string(),
        "block" | "reject" => "block".to_string(),
        _ => "auto".to_string(),
    }
}

pub fn canonical_dns_mode(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "gateway" => "gateway".to_string(),
        "off" | "none" => "off".to_string(),
        _ => "hijack".to_string(),
    }
}

/// Validate TUN settings before saving from the UI.
pub fn validate_tun(t: &TunSettings) -> Result<(), String> {
    let stack = t.stack.trim().to_ascii_lowercase();
    if !matches!(stack.as_str(), "gvisor" | "system" | "mixed") {
        return Err("TUN stack must be gvisor, system or mixed.".into());
    }
    let integration = t.integration.trim().to_ascii_lowercase();
    if !matches!(integration.as_str(), "singbox" | "xray_route_only") && !(cfg!(target_os="linux") && integration=="linux_helper") {
        return Err("TUN integration must be sing-box TUN or Xray route-only.".into());
    }
    if !(1280..=65_535).contains(&t.mtu) {
        return Err("TUN MTU must be between 1280 and 65535.".into());
    }
    let iface = t.interface_name.trim();
    if iface.is_empty() {
        return Err("TUN interface name must not be empty.".into());
    }
    if iface.len() > 15 || iface.chars().any(char::is_whitespace) {
        return Err("TUN interface name must be 1–15 characters without whitespace.".into());
    }
    let ipv4 = t.ipv4_address.trim();
    if !ipv4.is_empty() {
        match parse_cidr(ipv4) {
            Some((ip, _)) if ip.is_ipv4() => {}
            _ => return Err("TUN IPv4 address must be an IPv4 CIDR such as 172.19.0.1/30.".into()),
        }
    }
    let ipv6 = t.ipv6_address.trim();
    if !ipv6.is_empty() {
        match parse_cidr(ipv6) {
            Some((ip, _)) if ip.is_ipv6() => {}
            _ => {
                return Err(
                    "TUN IPv6 address must be an IPv6 CIDR such as fdfe:dcba:9876::1/126.".into(),
                );
            }
        }
    }
    if t.enabled && ipv4.is_empty() && ipv6.is_empty() {
        return Err("TUN mode needs at least one IPv4 or IPv6 address.".into());
    }
    validate_cidr_list(&t.route_addresses, "TUN route addresses")?;
    validate_cidr_list(&t.route_exclude_addresses, "TUN route exclude addresses")?;
    let icmp = t.icmp_policy.trim().to_ascii_lowercase();
    if !matches!(icmp.as_str(), "auto" | "direct" | "proxy" | "block") {
        return Err("ICMP policy must be auto, direct, proxy or block.".into());
    }
    let dns = t.dns_mode.trim().to_ascii_lowercase();
    if !matches!(dns.as_str(), "hijack" | "gateway" | "off") {
        return Err("TUN DNS mode must be hijack, gateway or off.".into());
    }
    if t.auto_redirect && !t.auto_route {
        return Err("Auto redirect requires auto route.".into());
    }
    Ok(())
}

/// Sanitize persisted TUN settings (clamp values, drop invalid CIDRs, fill defaults).
pub fn sanitize_tun(t: &mut TunSettings) {
    t.integration = canonical_integration(&t.integration);
    t.stack = canonical_stack(&t.stack);
    if !(1280..=65_535).contains(&t.mtu) {
        t.mtu = TunSettings::default().mtu;
    }
    t.interface_name = t.interface_name.trim().to_string();
    if t.interface_name.is_empty()
        || t.interface_name.len() > 15
        || t.interface_name.chars().any(char::is_whitespace)
    {
        t.interface_name = DEFAULT_TUN_INTERFACE.to_string();
    }
    t.ipv4_address = t.ipv4_address.trim().to_string();
    if !t.ipv4_address.is_empty() {
        match parse_cidr(&t.ipv4_address) {
            Some((ip, p)) if ip.is_ipv4() => t.ipv4_address = format!("{ip}/{p}"),
            _ => t.ipv4_address.clear(),
        }
    }
    t.ipv6_address = t.ipv6_address.trim().to_string();
    if !t.ipv6_address.is_empty() {
        match parse_cidr(&t.ipv6_address) {
            Some((ip, p)) if ip.is_ipv6() => t.ipv6_address = format!("{ip}/{p}"),
            _ => t.ipv6_address.clear(),
        }
    }
    if t.enabled && t.ipv4_address.is_empty() && t.ipv6_address.is_empty() {
        t.ipv4_address = TunSettings::default().ipv4_address.clone();
    }
    t.icmp_policy = canonical_icmp_policy(&t.icmp_policy);
    t.dns_mode = canonical_dns_mode(&t.dns_mode);
    t.route_addresses = parse_cidr_list(&t.route_addresses).join(",");
    t.route_exclude_addresses = parse_cidr_list(&t.route_exclude_addresses).join(",");
    if t.auto_redirect && !t.auto_route {
        t.auto_redirect = false;
    }
}

/// Whether sing-box should hijack DNS queries for the TUN inbound.
pub fn wants_hijack_dns(t: &TunSettings) -> bool {
    if !t.enabled {
        return false;
    }
    match t.dns_mode.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => false,
        "gateway" => t.auto_system_dns,
        _ => true,
    }
}

/// Translate TUN settings to a sing-box 1.13 `tun` inbound object tagged `tun`.
/// `mixed_port` is only used for the optional `platform.http_proxy` bridge.
pub fn singbox_tun_inbound(t: &TunSettings, mixed_port: Option<u16>) -> Result<Value, String> {
    validate_tun(t)?;
    let mut m = Map::new();
    m.insert("type".to_string(), json!("tun"));
    m.insert("tag".to_string(), json!("tun"));
    m.insert("interface_name".to_string(), json!(t.interface_name.trim()));
    let addrs = addresses(t);
    if addrs.is_empty() {
        return Err("TUN mode needs at least one IPv4 or IPv6 address.".into());
    }
    m.insert("address".to_string(), json!(addrs));
    m.insert("mtu".to_string(), json!(t.mtu));
    m.insert("auto_route".to_string(), json!(t.auto_route));
    m.insert("strict_route".to_string(), json!(t.strict_route));
    m.insert("stack".to_string(), json!(canonical_stack(&t.stack)));
    let route_addresses = parse_cidr_list(&t.route_addresses);
    if !route_addresses.is_empty() {
        m.insert("route_address".to_string(), json!(route_addresses));
    }
    let excludes = parse_cidr_list(&t.route_exclude_addresses);
    if !excludes.is_empty() {
        m.insert("route_exclude_address".to_string(), json!(excludes));
    }
    if t.auto_redirect && t.auto_route {
        m.insert("auto_redirect".to_string(), json!(true));
    }
    if t.platform_http_proxy
        && let Some(port) = mixed_port
        && port > 0
    {
        m.insert(
            "platform".to_string(),
            json!({
                "http_proxy": {
                    "enabled": true,
                    "server": "127.0.0.1",
                    "server_port": port
                }
            }),
        );
    }
    Ok(Value::Object(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_off_and_valid() {
        let t = TunSettings::default();
        assert!(!t.enabled);
        assert!(!t.native_singbox());
        assert!(!t.route_only_frontend());
        assert_eq!(t.mtu, 9000);
        assert_eq!(t.stack, "mixed");
        assert_eq!(t.ipv4_address, "172.19.0.1/30");
        assert_eq!(t.ipv6_address, "fdfe:dcba:9876::1/126");
        validate_tun(&t).unwrap();
    }

    #[test]
    fn cidr_lists_drop_invalid_and_normalize() {
        assert_eq!(
            parse_cidr_list("10.0.0.0/8, 192.168.1.1, bad, 2001:db8::/32"),
            vec!["10.0.0.0/8", "192.168.1.1/32", "2001:db8::/32"]
        );
        assert!(validate_cidr_list("10.0.0.0/8,bogus", "test").is_err());
        assert_eq!(
            validate_cidr_list("10.0.0.0/8\n2001:db8::/32", "test").unwrap(),
            vec!["10.0.0.0/8", "2001:db8::/32"]
        );
    }

    #[test]
    fn validation_rejects_bad_values() {
        let mut t = TunSettings::default();
        t.stack = "bogus".into();
        assert!(validate_tun(&t).is_err());
        let mut t = TunSettings::default();
        t.ipv4_address = "10.0.0.1/33".into();
        assert!(validate_tun(&t).is_err());
        let mut t = TunSettings::default();
        t.ipv6_address = "10.0.0.1/30".into();
        assert!(validate_tun(&t).is_err());
        let mut t = TunSettings::default();
        t.mtu = 100;
        assert!(validate_tun(&t).is_err());
        let mut t = TunSettings::default();
        t.auto_route = false;
        t.auto_redirect = true;
        assert!(validate_tun(&t).is_err());
        let mut t = TunSettings::default();
        t.enabled = true;
        t.ipv4_address.clear();
        t.ipv6_address.clear();
        assert!(validate_tun(&t).is_err());
    }

    #[test]
    fn sanitize_fixes_bad_fields() {
        let mut t = TunSettings {
            enabled: true,
            stack: "weird".into(),
            mtu: 1,
            interface_name: " ".into(),
            ipv4_address: "bad".into(),
            ipv6_address: "".into(),
            icmp_policy: "nope".into(),
            dns_mode: "nope".into(),
            route_exclude_addresses: "10.0.0.0/8, bogus".into(),
            auto_route: false,
            auto_redirect: true,
            ..TunSettings::default()
        };
        sanitize_tun(&mut t);
        assert_eq!(t.stack, "mixed");
        assert_eq!(t.mtu, 9000);
        assert_eq!(t.interface_name, DEFAULT_TUN_INTERFACE);
        // Both addresses ended up empty while enabled: default IPv4 is restored.
        assert_eq!(t.ipv4_address, "172.19.0.1/30");
        assert_eq!(t.icmp_policy, "auto");
        assert_eq!(t.dns_mode, "hijack");
        assert_eq!(t.route_exclude_addresses, "10.0.0.0/8");
        assert!(!t.auto_redirect);
    }

    #[test]
    fn inbound_uses_current_schema_fields() {
        let mut t = TunSettings {
            enabled: true,
            stack: "gvisor".into(),
            mtu: 1400,
            auto_redirect: true,
            route_exclude_addresses: "192.168.0.0/16, 2001:db8::/32".into(),
            route_addresses: "0.0.0.0/0,::/0".into(),
            platform_http_proxy: true,
            ..TunSettings::default()
        };
        let v = singbox_tun_inbound(&t, Some(20808)).unwrap();
        assert_eq!(v["type"], "tun");
        assert_eq!(v["tag"], "tun");
        assert_eq!(v["interface_name"], "bifrost0");
        assert_eq!(
            v["address"],
            json!(["172.19.0.1/30", "fdfe:dcba:9876::1/126"])
        );
        assert!(v.get("inet4_address").is_none());
        assert!(v.get("inet6_address").is_none());
        assert_eq!(v["mtu"], 1400);
        assert_eq!(v["stack"], "gvisor");
        assert_eq!(v["auto_route"], true);
        assert_eq!(v["strict_route"], true);
        assert_eq!(v["auto_redirect"], true);
        assert_eq!(v["route_address"], json!(["0.0.0.0/0", "::/0"]));
        assert_eq!(
            v["route_exclude_address"],
            json!(["192.168.0.0/16", "2001:db8::/32"])
        );
        assert_eq!(v["platform"]["http_proxy"]["server_port"], 20808);

        // IPv4-only configuration omits IPv6.
        t.ipv6_address.clear();
        let v = singbox_tun_inbound(&t, None).unwrap();
        assert_eq!(v["address"], json!(["172.19.0.1/30"]));
        assert!(v.get("platform").is_none());
        assert_eq!(gateway_address(&t).as_deref(), Some("172.19.0.1"));
    }

    #[test]
    fn hijack_dns_modes() {
        let mut t = TunSettings::default();
        assert!(!wants_hijack_dns(&t)); // disabled
        t.enabled = true;
        assert!(wants_hijack_dns(&t)); // hijack
        t.dns_mode = "off".into();
        assert!(!wants_hijack_dns(&t));
        t.dns_mode = "gateway".into();
        t.auto_system_dns = true;
        assert!(wants_hijack_dns(&t));
        t.auto_system_dns = false;
        assert!(!wants_hijack_dns(&t));
    }
}
