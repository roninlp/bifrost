//! DNS setting helpers: sanitization, validation and shared parsing used by
//! config generation and the UI.

use std::collections::BTreeMap;
use std::net::IpAddr;

use crate::model::DnsSettings;

pub const DEFAULT_DIRECT_DNS: &str = "223.5.5.5";
pub const DEFAULT_REMOTE_DNS: &str = "1.1.1.1";
pub const DEFAULT_BOOTSTRAP_DNS: &str = "8.8.8.8";
pub const DEFAULT_FAKEIP_IPV4_RANGE: &str = "198.18.0.0/15";
pub const DEFAULT_FAKEIP_IPV6_RANGE: &str = "fc00::/18";

/// Well-known host mappings similar to v2rayN's predefined hosts. These are
/// public DNS provider hostnames, never credentials or private endpoints.
pub fn common_hosts() -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let entries: &[(&str, &[&str])] = &[
        ("localhost", &["127.0.0.1", "::1"]),
        ("dns.google", &["8.8.8.8", "8.8.4.4", "2001:4860:4860::8888", "2001:4860:4860::8844"]),
        ("dns.alidns.com", &["223.5.5.5", "223.6.6.6", "2400:3200::1", "2400:3200:baba::1"]),
        ("dns.pub", &["1.12.12.12", "120.53.53.53"]),
        ("doh.pub", &["1.12.12.12", "120.53.53.53"]),
        ("one.one.one.one", &["1.1.1.1", "1.0.0.1", "2606:4700:4700::1111", "2606:4700:4700::1001"]),
        ("cloudflare-dns.com", &["1.1.1.1", "1.0.0.1", "2606:4700:4700::1111", "2606:4700:4700::1001"]),
        ("dns.quad9.net", &["9.9.9.9", "149.112.112.112", "2620:fe::fe", "2620:fe::9"]),
    ];
    for (host, ips) in entries {
        out.insert(
            (*host).to_string(),
            ips.iter().map(|s| (*s).to_string()).collect(),
        );
    }
    out
}

/// Parse the local system hosts file when available. Errors are ignored.
pub fn system_hosts() -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for path in system_hosts_paths() {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (domain, ips) in parse_hosts_table(&text) {
            out.entry(domain).or_insert(ips);
        }
    }
    out
}

fn system_hosts_paths() -> Vec<std::path::PathBuf> {
    #[cfg(unix)]
    {
        vec![std::path::PathBuf::from("/etc/hosts")]
    }
    #[cfg(windows)]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        vec![std::path::PathBuf::from(root).join("System32\\drivers\\etc\\hosts")]
    }
    #[cfg(not(any(unix, windows)))]
    {
        Vec::new()
    }
}

/// Parse a `domain ip [ip…]` table (also accepts standard hosts `ip domain [alias…]`
/// lines). Comments (`#`) and blank lines are ignored; malformed lines are skipped.
pub fn parse_hosts_table(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            continue;
        }
        if let Ok(ip) = tokens[0].parse::<IpAddr>() {
            // Standard hosts format: ip domain [domain…]
            for host in &tokens[1..] {
                if let Some(host) = normalize_host_name(host) {
                    push_host_entry(&mut out, host, vec![ip.to_string()]);
                }
            }
            continue;
        }
        let Some(host) = normalize_host_name(tokens[0]) else {
            continue;
        };
        let mut ips = Vec::new();
        for token in &tokens[1..] {
            if let Ok(ip) = token.parse::<IpAddr>() {
                let ip = ip.to_string();
                if !ips.contains(&ip) {
                    ips.push(ip);
                }
            }
        }
        if !ips.is_empty() {
            push_host_entry(&mut out, host, ips);
        }
    }
    out
}

fn push_host_entry(out: &mut Vec<(String, Vec<String>)>, host: String, ips: Vec<String>) {
    if let Some((_, existing)) = out.iter_mut().find(|(h, _)| *h == host) {
        for ip in ips {
            if !existing.contains(&ip) {
                existing.push(ip);
            }
        }
    } else {
        out.push((host, ips));
    }
}

fn normalize_host_name(raw: &str) -> Option<String> {
    let host = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host.len() > 253
        || host.contains('/')
        || host.contains(':')
        || host.chars().any(char::is_whitespace)
    {
        None
    } else {
        Some(host)
    }
}

/// Validate the custom hosts table for the UI. Returns the first bad line.
pub fn validate_hosts_table(text: &str) -> Result<(), String> {
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            return Err(format!(
                "Hosts line {}: expected `domain ip [ip…]`",
                idx + 1
            ));
        }
        if tokens[0].parse::<IpAddr>().is_ok() {
            if tokens[1..].iter().any(|h| normalize_host_name(h).is_none()) {
                return Err(format!("Hosts line {}: invalid hostname", idx + 1));
            }
            continue;
        }
        if normalize_host_name(tokens[0]).is_none() {
            return Err(format!("Hosts line {}: invalid domain", idx + 1));
        }
        for token in &tokens[1..] {
            if token.parse::<IpAddr>().is_err() {
                return Err(format!(
                    "Hosts line {}: `{token}` is not an IP address",
                    idx + 1
                ));
            }
        }
    }
    Ok(())
}

/// Effective hosts map: common hosts, then system hosts (without overriding),
/// then custom entries (which override).
pub fn effective_hosts(d: &DnsSettings) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    if d.add_common_hosts {
        out.extend(common_hosts());
    }
    if d.use_system_hosts {
        for (host, ips) in system_hosts() {
            out.entry(host).or_insert(ips);
        }
    }
    for (host, ips) in parse_hosts_table(&d.hosts) {
        out.insert(host, ips);
    }
    out
}

/// Split a DNS server list (comma, semicolon, newline or whitespace separated),
/// falling back to `default` when empty.
pub fn split_dns_addresses(text: &str, default: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in text.split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r' || c.is_whitespace()) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if !out.iter().any(|s| s == token) {
            out.push(token.to_string());
        }
    }
    if out.is_empty() {
        out.push(default.to_string());
    }
    out
}

/// Parse a CIDR / bare IP and validate its prefix length.
pub fn parse_cidr(value: &str) -> Option<(IpAddr, u8)> {
    let t = value.trim();
    if t.is_empty() {
        return None;
    }
    let (ip_part, prefix_part) = match t.split_once('/') {
        Some((ip, prefix)) => (ip.trim(), Some(prefix.trim())),
        None => (t, None),
    };
    let ip: IpAddr = ip_part.parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    match prefix_part {
        Some(p) => {
            let p: u8 = p.parse().ok()?;
            (p <= max).then_some((ip, p))
        }
        None => Some((ip, max)),
    }
}

pub fn validate_cidr_family(value: &str, ipv6: bool) -> bool {
    matches!(parse_cidr(value), Some((ip, _)) if ip.is_ipv6() == ipv6)
}

pub fn normalize_cidr(value: &str) -> Option<String> {
    let (ip, prefix) = parse_cidr(value)?;
    Some(format!("{ip}/{prefix}"))
}

/// Expected IPs and regional `geoip:<region>` tokens for direct-domain validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExpectedIps {
    pub cidrs: Vec<String>,
    pub regions: Vec<String>,
}

pub fn parse_expected_ips(text: &str) -> ExpectedIps {
    let mut out = ExpectedIps::default();
    for raw in text.split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r' || c.is_whitespace()) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if let Some(region) = lower.strip_prefix("geoip:") {
            let region = region.trim();
            if is_valid_region(region) && !out.regions.iter().any(|r| r == region) {
                out.regions.push(region.to_string());
            }
            continue;
        }
        if let Some(cidr) = normalize_cidr(token)
            && !out.cidrs.contains(&cidr)
        {
            out.cidrs.push(cidr);
        }
    }
    out
}

fn is_valid_region(region: &str) -> bool {
    !region.is_empty()
        && region.len() <= 64
        && region
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '@')
}

/// Validate direct expected IPs text for the UI.
pub fn validate_expected_ips(text: &str) -> Result<(), String> {
    for raw in text.split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r' || c.is_whitespace()) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if let Some(region) = lower.strip_prefix("geoip:") {
            if !is_valid_region(region.trim()) {
                return Err(format!("Invalid geoip region `{token}`"));
            }
            continue;
        }
        if normalize_cidr(token).is_none() {
            return Err(format!("Invalid IP/CIDR `{token}`"));
        }
    }
    Ok(())
}

pub fn normalize_expected_ips(text: &str) -> String {
    let parsed = parse_expected_ips(text);
    let mut parts: Vec<String> = parsed.regions.into_iter().map(|r| format!("geoip:{r}")).collect();
    parts.extend(parsed.cidrs);
    parts.join(", ")
}

/// Whether a Geosite name belongs to a region (cn, geolocation-cn, tld-cn, cn@x).
pub fn geosite_matches_region(name: &str, region: &str) -> bool {
    let name = name.trim().trim_start_matches("geosite:").to_ascii_lowercase();
    let region = region.trim().to_ascii_lowercase();
    if name.is_empty() || region.is_empty() {
        return false;
    }
    name == region
        || name.ends_with(&format!("-{region}"))
        || name.ends_with(&format!("@{region}"))
}

/// Canonical Xray-style resolution strategy used by `Strategy4Freedom`,
/// `Strategy4Proxy` and `Strategy4ProxyDial`.
pub fn canonical_dns_strategy(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "useip" | "use_ip" | "use-ip" | "prefer_ipv4" | "prefer-ipv4" | "prefer_ipv6" | "prefer-ipv6" => {
            "UseIP".to_string()
        }
        "useipv4" | "use_ipv4" | "use-ipv4" | "ipv4_only" | "ipv4-only" | "ipv4" => {
            "UseIPv4".to_string()
        }
        "useipv6" | "use_ipv6" | "use-ipv6" | "ipv6_only" | "ipv6-only" | "ipv6" => {
            "UseIPv6".to_string()
        }
        _ => "AsIs".to_string(),
    }
}

/// Map a DNS strategy to a sing-box resolver strategy (empty = no override).
pub fn singbox_strategy_for_dns(value: &str) -> String {
    match canonical_dns_strategy(value).as_str() {
        "UseIP" => "prefer_ipv4".to_string(),
        "UseIPv4" => "ipv4_only".to_string(),
        "UseIPv6" => "ipv6_only".to_string(),
        _ => String::new(),
    }
}

/// Xray FakeDNS `poolSize` derived from the pool range, matching Xray's
/// constraints (fallback 65535, saturated to i64::MAX for huge IPv6 ranges).
pub fn fakeip_pool_size(range: &str) -> i64 {
    let Some((ip, prefix)) = parse_cidr(range) else {
        return 65_535;
    };
    let bits = if ip.is_ipv4() { 32u32 } else { 128u32 };
    if prefix == 0 {
        return if ip.is_ipv4() { 4_294_967_295 } else { i64::MAX };
    }
    let host_bits = bits - prefix as u32;
    if host_bits == 0 {
        return 65_535;
    }
    if host_bits >= 63 {
        return i64::MAX;
    }
    ((1u64 << host_bits) - 1) as i64
}

/// Validate fake IP range(s) for the UI.
pub fn validate_fakeip_ranges(d: &DnsSettings) -> Result<(), String> {
    if !validate_cidr_family(&d.fakeip_ipv4_range, false) {
        return Err("FakeIP IPv4 range must be a valid IPv4 CIDR (e.g. 198.18.0.0/15).".into());
    }
    if d.fakeip_ipv6_enabled && !validate_cidr_family(&d.fakeip_ipv6_range, true) {
        return Err("FakeIP IPv6 range must be a valid IPv6 CIDR (e.g. fc00::/18).".into());
    }
    Ok(())
}

/// Sanitize DNS settings in place (called by backend settings sanitization and
/// the UI's DNS save path).
pub fn sanitize_dns(d: &mut DnsSettings) {
    d.hosts = normalize_multiline(&d.hosts);
    d.direct_dns = d.direct_dns.trim().to_string();
    if d.direct_dns.is_empty() {
        d.direct_dns = DEFAULT_DIRECT_DNS.to_string();
    }
    d.remote_dns = d.remote_dns.trim().to_string();
    if d.remote_dns.is_empty() {
        d.remote_dns = DEFAULT_REMOTE_DNS.to_string();
    }
    d.bootstrap_dns = d.bootstrap_dns.trim().to_string();
    if d.bootstrap_dns.is_empty() {
        d.bootstrap_dns = DEFAULT_BOOTSTRAP_DNS.to_string();
    }
    d.direct_expected_ips = normalize_expected_ips(&d.direct_expected_ips);
    d.fakeip_ipv4_range = d.fakeip_ipv4_range.trim().to_string();
    if !validate_cidr_family(&d.fakeip_ipv4_range, false) {
        d.fakeip_ipv4_range = DEFAULT_FAKEIP_IPV4_RANGE.to_string();
    }
    d.fakeip_ipv6_range = d.fakeip_ipv6_range.trim().to_string();
    if !validate_cidr_family(&d.fakeip_ipv6_range, true) {
        d.fakeip_ipv6_range = DEFAULT_FAKEIP_IPV6_RANGE.to_string();
    }
    d.fakeip_filter = normalize_multiline(&d.fakeip_filter);
    d.strategy_freedom = canonical_dns_strategy(&d.strategy_freedom);
    d.strategy_proxy = canonical_dns_strategy(&d.strategy_proxy);
    d.strategy_proxy_dial = canonical_dns_strategy(&d.strategy_proxy_dial);
    d.xray_dns_json = d.xray_dns_json.trim().to_string();
    d.singbox_dns_json = d.singbox_dns_json.trim().to_string();
}

fn normalize_multiline(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_table_parses_both_formats_and_validates() {
        let text = "resolver.example 1.1.1.1 2606:4700:4700::1111\n10.0.0.5 printer.local # comment";
        let parsed = parse_hosts_table(text);
        assert_eq!(parsed[0].0, "resolver.example");
        assert_eq!(parsed[0].1, vec!["1.1.1.1", "2606:4700:4700::1111"]);
        assert_eq!(parsed[1], ("printer.local".to_string(), vec!["10.0.0.5".to_string()]));
        assert!(validate_hosts_table(text).is_ok());
        assert!(validate_hosts_table("bad.example not-an-ip").is_err());
        assert!(validate_hosts_table("only-one-token").is_err());
    }

    #[test]
    fn expected_ips_and_strategies_normalize() {
        let parsed = parse_expected_ips("192.168.0.0/16, geoip:CN, geoip:us, bad");
        assert_eq!(parsed.cidrs, vec!["192.168.0.0/16"]);
        assert_eq!(parsed.regions, vec!["cn", "us"]);
        assert!(validate_expected_ips("192.168.0.0/16, geoip:cn").is_ok());
        assert!(validate_expected_ips("not-an-ip").is_err());
        assert!(validate_expected_ips("geoip:").is_err());
        assert!(geosite_matches_region("geolocation-cn", "cn"));
        assert!(geosite_matches_region("cn", "cn"));
        assert!(!geosite_matches_region("google", "cn"));
        assert_eq!(canonical_dns_strategy("useipv4"), "UseIPv4");
        assert_eq!(canonical_dns_strategy("prefer_ipv6"), "UseIP");
        assert_eq!(canonical_dns_strategy("nonsense"), "AsIs");
        assert_eq!(singbox_strategy_for_dns("UseIPv4"), "ipv4_only");
        assert_eq!(singbox_strategy_for_dns("AsIs"), "");
    }

    #[test]
    fn fakeip_pool_sizes_match_xray_constraints() {
        assert_eq!(fakeip_pool_size("198.18.0.0/15"), 131_071);
        assert_eq!(fakeip_pool_size("198.18.0.0/31"), 1);
        assert_eq!(fakeip_pool_size("198.18.0.1/32"), 65_535);
        assert_eq!(fakeip_pool_size("fc00::/64"), i64::MAX);
        assert_eq!(fakeip_pool_size("fc00::/66"), (1i64 << 62) - 1);
        assert_eq!(fakeip_pool_size("fc00::/127"), 1);
        assert_eq!(fakeip_pool_size("invalid"), 65_535);
    }

    #[test]
    fn sanitize_dns_normalizes_and_falls_back() {
        let mut d = DnsSettings {
            hosts: "  resolver.example 1.1.1.1  \n\n".into(),
            direct_dns: "  ".into(),
            remote_dns: " 9.9.9.9 ".into(),
            direct_expected_ips: "geoip:CN, 10.0.0.0/8, bad".into(),
            fakeip_ipv4_range: "nonsense".into(),
            fakeip_ipv6_range: "".into(),
            strategy_freedom: "prefer_ipv4".into(),
            strategy_proxy: "ipv4_only".into(),
            strategy_proxy_dial: "bogus".into(),
            ..DnsSettings::default()
        };
        sanitize_dns(&mut d);
        assert_eq!(d.hosts, "resolver.example 1.1.1.1");
        assert_eq!(d.direct_dns, DEFAULT_DIRECT_DNS);
        assert_eq!(d.remote_dns, "9.9.9.9");
        assert_eq!(d.bootstrap_dns, DEFAULT_BOOTSTRAP_DNS);
        assert_eq!(d.direct_expected_ips, "geoip:cn, 10.0.0.0/8");
        assert_eq!(d.fakeip_ipv4_range, DEFAULT_FAKEIP_IPV4_RANGE);
        assert_eq!(d.fakeip_ipv6_range, DEFAULT_FAKEIP_IPV6_RANGE);
        assert_eq!(d.strategy_freedom, "UseIP");
        assert_eq!(d.strategy_proxy, "UseIPv4");
        assert_eq!(d.strategy_proxy_dial, "AsIs");
    }
}
